use super::*;
use crate::App;
use ch_core::{host::MemorySecretStore,runtime::CoreConfig};
use std::{path::Path,sync::{Condvar,atomic::AtomicUsize},time::Duration};
use tokio::sync::Notify;

fn config(path:&Path)->CoreConfig {CoreConfig::new(path,Arc::new(MemorySecretStore::new()))}
async fn fixture()->(tempfile::TempDir,Arc<App>) {
    let temp=tempfile::tempdir().unwrap();let app=Arc::new(App::open(config(temp.path()),None).await.unwrap());(temp,app)
}
fn defaults()->Value {json!({"theme":"dark","accent":"#9dd6c4","incomingBubble":null,"outgoingBubble":null,"locale":"en","notifications":{"enabled":true,"reactions":true,"sound":true,"excludedAccounts":[]}})}
fn chosen()->Value {json!({"theme":"light","accent":"#ABCDEF","incomingBubble":"#000000","outgoingBubble":"#FFFFFF","locale":"ru","notifications":{"enabled":true,"reactions":true,"sound":true,"excludedAccounts":[]}})}
async fn get(app:&App)->Value {app.request(json!({"method":"getAppPreferences","params":{}})).await}
async fn save(app:&App,expected:&str,preferences:Value)->Value {
    app.request(json!({"method":"saveAppPreferences","params":{"expectedRevision":expected,"preferences":preferences}})).await
}
async fn raw(app:&App)->Option<String> {
    app.read(|db|db.conn().query_row("SELECT value_json FROM settings WHERE key=?1",[KEY],|row|row.get(0))
        .optional().map_err(ch_db::Error::from).map_err(Failure::from)).await.unwrap()
}
async fn set_raw(app:&App,value:&str) {
    let value=value.to_owned();app.read(move|db| {db.conn().execute("INSERT INTO settings(key,value_json,updated_at) VALUES(?1,?2,0)
        ON CONFLICT(key) DO UPDATE SET value_json=excluded.value_json",[KEY,&value]).map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();
}
fn pref_events(rx:&mut broadcast::Receiver<Invalidation>)->usize {
    let mut count=0;while let Ok(event)=rx.try_recv() {if matches!(event,Invalidation::Preferences) {count+=1;}}count
}

#[tokio::test]
async fn local_activity_visibility_and_clear_follow_the_persisted_choice_and_exact_dm() {
    let (_temp, app) = fixture().await;
    app.read(|db| {
        let conn = db.conn();
        ch_db::upsert_plugin(conn, &ch_db::PluginRow {
            plugin_id: "fixture".into(), name: "Synthetic archive".into(), version: "0.0.1".into(),
            api_version: "1.0.0".into(), install_dir: None, brand_color: None, icon_path: None,
            manifest_json: None, enabled: false, installed: false, first_seen_at: 1, last_seen_at: 1,
        })?;
        for account in ["archive-a", "archive-b"] {
            ch_db::create_account(conn, account, "fixture", None, &Default::default())?;
            for (chat, kind, peer, self_chat) in [
                ("dm", "dm", "peer", false), ("self", "dm", "self", true), ("group", "group", "peer", false),
            ] {
                ch_db::insert_conversation(conn, &ch_db::ConversationRow {
                    account_id: account.into(), chat_id: chat.into(), kind: kind.into(),
                    peer_user_id: Some(peer.into()), is_self_chat: self_chat, ..Default::default()
                })?;
            }
            for offset in 0..12 {
                ch_db::insert_presence_log(conn, &ch_db::PresenceLogRow {
                    account_id: account.into(), user_id: "peer".into(), at: 100 + offset,
                    kind: "online".into(), ..Default::default()
                })?;
            }
        }
        Ok(())
    }).await.unwrap();
    async fn activity(app: &App, account: &str, chat: &str) -> Value {
        app.request(json!({"method":"getLocalActivity","params":{"thread":{"accountId":account,"chatId":chat,"topicId":null}}})).await
    }
    let empty = json!({"ok":true,"value":null});
    assert_eq!(activity(&app, "archive-a", "dm").await, empty);
    let mut preferences = defaults();
    preferences["trackLastSeen"] = json!(true);
    assert_eq!(save(&app, "0", preferences.clone()).await["ok"], true);
    let first = activity(&app, "archive-a", "dm").await;
    let second = activity(&app, "archive-b", "dm").await;
    assert_eq!(first["value"]["entries"].as_array().unwrap().len(), 10);
    assert_eq!(first["value"]["entries"][0]["at"], "111");
    assert_eq!(first["value"]["entries"][9]["at"], "102");
    assert_eq!(activity(&app, "archive-a", "group").await, empty);
    assert_eq!(activity(&app, "archive-a", "self").await, empty);
    let clear = |peer, stamp| json!({"method":"clearLocalActivity","params":{
        "thread":first["value"]["thread"],"userId":peer,"incarnation":stamp
    }});
    assert_eq!(app.request(clear("other", &first["value"]["incarnation"])).await["error"]["code"], "conflict");
    assert_eq!(app.request(clear("peer", &second["value"]["incarnation"])).await["error"]["code"], "conflict");

    preferences["trackLastSeen"] = json!(false);
    assert_eq!(save(&app, "1", preferences.clone()).await["ok"], true);
    assert_eq!(activity(&app, "archive-a", "dm").await, empty);
    assert_eq!(app.request(clear("peer", &first["value"]["incarnation"])).await["error"]["code"], "conflict");
    preferences["trackLastSeen"] = json!(true);
    assert_eq!(save(&app, "2", preferences).await["ok"], true);
    assert_eq!(activity(&app, "archive-a", "dm").await, first);
    assert_eq!(app.request(clear("peer", &first["value"]["incarnation"])).await, empty);
    assert_eq!(activity(&app, "archive-a", "dm").await["value"]["entries"], json!([]));
    assert_eq!(activity(&app, "archive-b", "dm").await, second);
    app.shutdown().await;
}
#[derive(Default)]
struct Gate {count:AtomicUsize,reached:Notify,open:Mutex<bool>,ready:Condvar}
impl Gate {
    fn hold(&self) {self.count.fetch_add(1,Ordering::SeqCst);self.reached.notify_waiters();let mut open=self.open.lock().unwrap();while !*open {open=self.ready.wait(open).unwrap();}}
    fn release(&self) {*self.open.lock().unwrap()=true;self.ready.notify_all();}
    async fn reached(&self,count:usize) {tokio::time::timeout(Duration::from_secs(5),async {loop {
        let next=self.reached.notified();if self.count.load(Ordering::SeqCst)>=count {break;}next.await;
    }}).await.unwrap();}
}
struct Release(Arc<Gate>);
impl Drop for Release {fn drop(&mut self) {self.0.release();}}
fn hold(app:&App,phase:&'static str)->(Arc<Gate>,Release) {
    let gate=Arc::new(Gate::default());let captured=gate.clone();
    *app.preferences.checkpoint.lock().unwrap()=Some(Arc::new(move|at|if at==phase {captured.hold();}));
    (gate.clone(),Release(gate))
}

#[tokio::test]
async fn defaults_are_global_read_only_and_save_is_canonical_atomic_and_evented() {
    let (_temp,app)=fixture().await;let mut events=app.subscribe();
    app.read(|db| {ch_db::set_setting(db.conn(),"other-setting",&json!({"keep":true}))?;Ok(())}).await.unwrap();
    let before=app.read(|db|Ok(ch_db::get_setting::<Value>(db.conn(),"other-setting")?)).await.unwrap();
    assert_eq!(get(&app).await,json!({"ok":true,"value":{"revision":"0","preferences":defaults()}}));
    assert!(raw(&app).await.is_none());assert_eq!(pref_events(&mut events),0);
    assert_eq!(app.dialog_locale().open_title(),"Choose a file");
    let saved=save(&app,"0",chosen()).await;assert_eq!(saved["ok"],true,"{saved}");assert_eq!(saved["value"]["revision"],"1");
    assert_eq!(saved["value"]["preferences"]["accent"],"#abcdef");assert_eq!(saved["value"]["preferences"]["outgoingBubble"],"#ffffff");
    assert_eq!(pref_events(&mut events),1);assert_eq!(app.dialog_locale().save_title(),"Сохранить новую копию");
    let stored:Value=serde_json::from_str(&raw(&app).await.unwrap()).unwrap();
    assert_eq!(stored["version"],2);assert_eq!(stored["revision"],1);assert_eq!(stored.as_object().unwrap().len(),8);
    assert_eq!(stored["locale"],"ru");assert!(stored.get("preferences").is_none());
    assert_eq!(app.read(|db|Ok(ch_db::get_setting::<Value>(db.conn(),"other-setting")?)).await.unwrap(),before);
    let before=raw(&app).await;let stale=save(&app,"0",defaults()).await;
    assert_eq!(stale["error"]["code"],"conflict");assert_eq!(raw(&app).await,before);assert_eq!(pref_events(&mut events),0);
    assert_eq!(get(&app).await["value"],saved["value"]);assert_eq!(pref_events(&mut events),0);app.shutdown().await;
}

#[tokio::test]
async fn optional_boolean_preferences_survive_legacy_saves_and_reopen() {
    let (temp, app) = fixture().await;
    let fields = ["streamerMode", "sendWithCtrlEnter", "markReadOnOpen"];
    for field in fields {
        for invalid in [Value::Null, json!("true"), json!(1)] {
            let mut input = defaults();
            input[field] = invalid;
            assert_eq!(save(&app, "0", input).await["error"]["code"], "invalid_request");
        }
    }
    let mut input = defaults();
    for field in fields { input[field] = json!(true); }
    let saved = save(&app, "0", input).await;
    let from_older_client = save(&app, "1", chosen()).await;
    for field in fields {
        assert_eq!(saved["value"]["preferences"][field], true);
        assert_eq!(from_older_client["value"]["preferences"][field], true);
    }
    app.shutdown().await;
    drop(app);

    let reopened = App::open(config(temp.path()), None).await.unwrap();
    let reopened_view = get(&reopened).await;
    let mut input = defaults();
    for field in fields {
        assert_eq!(reopened_view["value"]["preferences"][field], true);
        input[field] = json!(false);
    }
    let reset = save(&reopened, "2", input).await;
    for field in fields { assert_eq!(reset["value"]["preferences"][field], false); }
    let preserved = save(&reopened, "3", chosen()).await;
    assert_eq!(preserved["value"]["revision"], "4");
    assert_eq!(preserved["value"]["preferences"]["markReadOnOpen"], false);
    reopened.shutdown().await;
}

#[tokio::test]
async fn auto_download_limits_are_complete_bounded_and_preserved_by_older_saves() {
    let (temp, app) = fixture().await;
    let limits = json!({
        "privateChats":{"photos":1,"videos":0,"files":4000,"audio":10},
        "groups":{"photos":0,"videos":20,"files":0,"audio":0},
        "channels":{"photos":100,"videos":0,"files":0,"audio":0}
    });
    assert!(get(&app).await["value"]["preferences"].get("autoDownload").is_none());
    for bad in [Value::Null, json!({}), json!({"privateChats":limits["privateChats"]})] {
        let mut input = defaults();
        input["autoDownload"] = bad;
        assert_eq!(save(&app, "0", input).await["error"]["code"], "invalid_request");
    }
    for invalid in [json!(4001), json!(-1), json!(1.5), json!(true)] {
        let mut input = defaults();
        input["autoDownload"] = limits.clone();
        input["autoDownload"]["groups"]["files"] = invalid;
        assert_eq!(save(&app, "0", input).await["error"]["code"], "invalid_request");
    }
    let mut input = defaults();
    input["autoDownload"] = limits.clone();
    let saved = save(&app, "0", input).await;
    assert_eq!(saved["value"]["preferences"]["autoDownload"], limits);
    assert_eq!(save(&app, "1", chosen()).await["value"]["preferences"]["autoDownload"], limits);
    app.shutdown().await;
    drop(app);
    let reopened = App::open(config(temp.path()), None).await.unwrap();
    assert_eq!(get(&reopened).await["value"]["preferences"]["autoDownload"], limits);
    reopened.shutdown().await;
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn tray_choices_apply_after_commit_and_survive_legacy_saves_and_reopen() {
    let (temp, app) = fixture().await;
    assert_eq!(app.tray_preferences(), TrayPreferences::default());
    let saved_tray = TrayPreferences {
        close_to_tray: false, start_hidden: true, escape_to_tray: true,
        unread_badge: false, count_muted: true,
    };
    for bad in [Value::Null, json!({"closeToTray": false}), json!({
        "closeToTray": true, "startHidden": false, "escapeToTray": false,
        "unreadBadge": true, "countMuted": false, "icon": true
    })] {
        let mut input = defaults();
        input["tray"] = bad;
        assert_eq!(save(&app, "0", input).await["error"]["code"], "invalid_request");
    }
    assert_eq!(app.tray_preferences(), TrayPreferences::default());

    let mut input = defaults();
    input["tray"] = json!(saved_tray);
    assert_eq!(save(&app, "0", input).await["value"]["preferences"]["tray"], json!(saved_tray));
    assert_eq!(app.tray_preferences(), saved_tray);
    let from_older_client = save(&app, "1", chosen()).await;
    assert_eq!(from_older_client["value"]["preferences"]["tray"], json!(saved_tray));
    app.shutdown().await;
    drop(app);
    let reopened = App::open(config(temp.path()), None).await.unwrap();
    assert_eq!(reopened.tray_preferences(), saved_tray);
    reopened.shutdown().await;
}

#[tokio::test]
async fn strict_wire_bounds_required_nullable_colors_and_unknown_keys_never_write() {
    let (_temp,app)=fixture().await;let mut events=app.subscribe();
    for field in ["theme","accent","incomingBubble","outgoingBubble","locale","notifications"] {
        let mut bad=defaults();bad.as_object_mut().unwrap().remove(field);assert_eq!(save(&app,"0",bad).await["ok"],false,"{field}");
    }
    for (field,value) in [("theme",json!("custom")),("locale",json!("de")),("accent",json!("#123")),("accent",json!("#12345678")),
        ("accent",json!("red")),("incomingBubble",json!("url(file:///private)")),("accent",json!("x".repeat(2048))),
        ("outgoingBubble",json!(4)),("accountId",json!("fake"))] {
        let mut bad=defaults();bad[field]=value;assert_eq!(save(&app,"0",bad).await["error"]["code"],"invalid_request","{field}");
    }
    for revision in ["","01","+1","-1","18446744073709551616"," 0"] {assert_eq!(save(&app,revision,defaults()).await["error"]["code"],"invalid_request");}
    for params in [json!({"expectedRevision":0,"preferences":defaults()}),json!({"expectedRevision":"0","preferences":defaults(),"path":"/private"})] {
        assert_eq!(app.request(json!({"method":"saveAppPreferences","params":params})).await["ok"],false);
    }
    assert!(raw(&app).await.is_none());assert_eq!(pref_events(&mut events),0);app.shutdown().await;
}

#[tokio::test]
async fn chat_appearance_is_validated_and_preserved_by_legacy_saves() {
    let (temp, app) = fixture().await;
    let appearance = json!({"avatarShape":"square","bubbleRadius":0,"messageTextSize":24,
        "bubbleWidth":55,"animationDuration":0,"compactChatList":true,"chatBackground":"dots"});
    let mut input = defaults();
    input["appearance"] = appearance.clone();
    for (field, invalid) in [("avatarShape", json!("triangle")), ("bubbleRadius", json!(-1)),
        ("messageTextSize", json!(25)), ("bubbleWidth", json!(54)), ("animationDuration", json!(401)),
        ("compactChatList", json!(1)), ("chatBackground", json!("url(https://example.invalid)"))] {
        let mut bad = input.clone();
        bad["appearance"][field] = invalid;
        assert_eq!(save(&app,"0",bad).await["error"]["code"], "invalid_request", "{field}");
    }
    let mut bad = input.clone();
    bad["appearance"] = Value::Null;
    assert_eq!(save(&app,"0",bad).await["error"]["code"], "invalid_request");
    assert!(raw(&app).await.is_none());

    let saved = save(&app,"0",input).await;
    assert_eq!(saved["value"]["preferences"]["appearance"], appearance);
    let legacy_save = save(&app,"1",chosen()).await;
    assert_eq!(legacy_save["value"]["preferences"]["appearance"], appearance);
    assert_eq!(legacy_save["value"]["revision"], "2");
    app.shutdown().await;
    drop(app);

    let reopened = App::open(config(temp.path()), None).await.unwrap();
    assert_eq!(get(&reopened).await["value"], legacy_save["value"]);
    reopened.shutdown().await;
}

#[tokio::test]
async fn malformed_future_and_excessive_persisted_documents_are_preserved_and_fail_reads_and_saves() {
    let (_temp,app)=fixture().await;
    let good=Stored::from_parts(1,Preferences::default());let good=serde_json::to_value(good).unwrap();
    let mut future=good.clone();future["version"]=json!(3);
    let mut corrupt=good.clone();corrupt["accent"]=json!("#bad");
    let mut unknown=good.clone();unknown["path"]=json!("/private");
    let mut missing=good;missing.as_object_mut().unwrap().remove("incomingBubble");
    for bad in ["{not-json".into(),future.to_string(),corrupt.to_string(),unknown.to_string(),missing.to_string()," ".repeat(8192)] {
        set_raw(&app,&bad).await;let mut events=app.subscribe();
        assert_eq!(get(&app).await["ok"],false);assert_eq!(save(&app,"1",chosen()).await["ok"],false);
        assert_eq!(raw(&app).await,Some(bad));assert_eq!(pref_events(&mut events),0);
    }app.shutdown().await;
}

#[tokio::test]
async fn revisions_preserve_u64_precision_and_exhaustion_does_not_wrap() {
    let (_temp,app)=fixture().await;
    set_raw(&app,&serde_json::to_string(&Stored::from_parts(9007199254740993,Preferences::default())).unwrap()).await;
    assert_eq!(get(&app).await["value"]["revision"],"9007199254740993");
    assert_eq!(save(&app,"9007199254740993",defaults()).await["value"]["revision"],"9007199254740994");
    set_raw(&app,&serde_json::to_string(&Stored::from_parts(u64::MAX,Preferences::default())).unwrap()).await;
    let before=raw(&app).await;assert_eq!(save(&app,"18446744073709551615",chosen()).await["error"]["code"],"conflict");
    assert_eq!(raw(&app).await,before);app.shutdown().await;
}

#[tokio::test]
async fn saved_preferences_and_native_dialog_locale_survive_reopen_without_implicit_writes() {
    let temp=tempfile::tempdir().unwrap();let app=App::open(config(temp.path()),None).await.unwrap();
    let saved=save(&app,"0",chosen()).await;let stored=raw(&app).await;app.shutdown().await;drop(app);
    let reopened=App::open(config(temp.path()),None).await.unwrap();
    assert_eq!(get(&reopened).await["value"],saved["value"]);assert_eq!(raw(&reopened).await,stored);
    assert_eq!(reopened.dialog_locale().open_title(),"Выбрать файл");reopened.shutdown().await;
}

#[tokio::test]
async fn actual_sqlite_write_failure_does_not_publish_or_change_preferences() {
    let (_temp,app)=fixture().await;let mut events=app.subscribe();
    app.read(|db| {db.conn().execute_batch("CREATE TRIGGER refuse_preferences BEFORE INSERT ON settings
        WHEN NEW.key='app.preferences.v1' BEGIN SELECT RAISE(ABORT,'synthetic-private-preference-error'); END;").map_err(ch_db::Error::from)?;Ok(())}).await.unwrap();
    let result=save(&app,"0",chosen()).await;assert_eq!(result["ok"],false);assert!(!result.to_string().contains("synthetic-private"));
    assert!(raw(&app).await.is_none());assert_eq!(pref_events(&mut events),0);assert_eq!(app.dialog_locale().open_title(),"Choose a file");app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn cancelled_save_caller_retains_actual_single_save_until_commit_and_emits_one_real_event() {
    let (_temp,app)=fixture().await;let mut events=app.subscribe();let (gate,_release)=hold(&app,"before_commit");
    let request={let app=app.clone();tokio::spawn(async move{save(&app,"0",chosen()).await})};gate.reached(1).await;
    request.abort();let _=request.await;assert_eq!(app.preferences.save.available_permits(),0);
    assert_eq!(save(&app,"0",defaults()).await["error"]["code"],"conflict");gate.release();
    let saved=tokio::time::timeout(Duration::from_secs(5),get(&app)).await.unwrap();
    assert_eq!(saved["value"]["revision"],"1");assert_eq!(saved["value"]["preferences"]["locale"],"ru");
    assert_eq!(pref_events(&mut events),1);assert_eq!(app.preferences.save.available_permits(),1);app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn four_actual_metadata_reads_are_bounded_even_after_their_callers_disappear() {
    let (_temp,app)=fixture().await;let (gate,_release)=hold(&app,"before_lock");let mut tasks=Vec::new();
    for _ in 0..READS {let app=app.clone();tasks.push(tokio::spawn(async move{get(&app).await}));}gate.reached(READS as usize).await;
    for task in tasks {task.abort();let _=task.await;}
    assert_eq!(app.preferences.reads.available_permits(),0);assert_eq!(get(&app).await["error"]["code"],"conflict");
    gate.release();tokio::time::timeout(Duration::from_secs(5),async {while app.preferences.reads.available_permits()!=READS as usize {tokio::time::sleep(Duration::from_millis(5)).await;}}).await.unwrap();
    assert!(raw(&app).await.is_none());app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn stop_before_commit_rolls_back_and_never_emits_preferences_invalidation() {
    let (_temp,app)=fixture().await;let mut events=app.subscribe();let (gate,_release)=hold(&app,"before_commit");
    let request={let app=app.clone();tokio::spawn(async move{save(&app,"0",chosen()).await})};gate.reached(1).await;
    app.preferences.close();gate.release();assert_eq!(request.await.unwrap()["ok"],false);
    assert!(raw(&app).await.is_none());assert_eq!(pref_events(&mut events),0);assert_eq!(app.dialog_locale().open_title(),"Choose a file");app.shutdown().await;
}

#[tokio::test(flavor="multi_thread",worker_threads=3)]
async fn cancelled_shutdown_waiter_still_drains_the_actual_preference_worker_and_directory() {
    let (temp,app)=fixture().await;let (gate,_release)=hold(&app,"before_lock");
    let request={let app=app.clone();tokio::spawn(async move{save(&app,"0",chosen()).await})};gate.reached(1).await;
    let closing={let app=app.clone();tokio::spawn(async move{app.shutdown().await})};
    tokio::time::timeout(Duration::from_secs(5),app.preferences.stop.cancelled()).await.unwrap();assert!(!closing.is_finished());
    closing.abort();let _=closing.await;assert!(App::open(config(temp.path()),None).await.is_err());
    let second={let app=app.clone();tokio::spawn(async move{app.shutdown().await})};assert!(!second.is_finished());
    gate.release();assert_eq!(request.await.unwrap()["ok"],false);tokio::time::timeout(Duration::from_secs(5),second).await.unwrap().unwrap();
    assert_eq!(app.preferences.save.available_permits(),1);assert!(raw(&app).await.is_none());
}

fn versioned(version:u32,revision:u64,theme:&str)->Value {
    json!({"version":version,"revision":revision,"theme":theme,"accent":"#abcdef",
        "incomingBubble":null,"outgoingBubble":null,"locale":"en"})
}

#[tokio::test]
async fn legacy_palette_reads_are_unchanged_and_only_explicit_cas_save_upgrades_the_key() {
    let (_temp,app)=fixture().await;
    app.read(|db| {ch_db::set_setting(db.conn(),"palette-unrelated",&json!({"keep":true}))?;Ok(())}).await.unwrap();
    for theme in ["dark","light"] {
        let mut legacy=versioned(1,9007199254740993,theme);
        legacy["accent"]=json!("#ABCDEF");legacy["locale"]=json!("ru");
        let encoded=legacy.to_string();set_raw(&app,&encoded).await;
        let mut events=app.subscribe();
        let before=app.read(|db|db.conn().query_row("SELECT total_changes()",[],|row|row.get::<_,i64>(0))
            .map_err(ch_db::Error::from).map_err(Failure::from)).await.unwrap();
        let view=get(&app).await;assert_eq!(view["ok"],true,"{view}");
        assert_eq!(view["value"]["revision"],"9007199254740993");assert_eq!(view["value"]["preferences"]["theme"],theme);
        assert_eq!(view["value"]["preferences"]["accent"],"#abcdef");
        assert_eq!(app.dialog_locale().open_title(),"Выбрать файл");
        assert_eq!(raw(&app).await.as_deref(),Some(encoded.as_str()));assert_eq!(pref_events(&mut events),0);
        let after=app.read(|db|db.conn().query_row("SELECT total_changes()",[],|row|row.get::<_,i64>(0))
            .map_err(ch_db::Error::from).map_err(Failure::from)).await.unwrap();assert_eq!(after,before);
        assert_eq!(save(&app,"0",defaults()).await["error"]["code"],"conflict");
        assert_eq!(raw(&app).await.as_deref(),Some(encoded.as_str()));assert_eq!(pref_events(&mut events),0);
        let mut next=view["value"]["preferences"].clone();next["theme"]=json!("night_green");
        let saved=save(&app,"9007199254740993",next).await;assert_eq!(saved["ok"],true,"{saved}");
        assert_eq!(saved["value"]["revision"],"9007199254740994");assert_eq!(pref_events(&mut events),1);
        let stored:Value=serde_json::from_str(&raw(&app).await.unwrap()).unwrap();
        assert_eq!(stored["version"],2);assert_eq!(stored["revision"],9007199254740994u64);assert_eq!(stored["theme"],"night_green");
        assert_eq!(stored.as_object().unwrap().len(),8);
        assert_eq!(app.read(|db|Ok(ch_db::get_setting::<Value>(db.conn(),"palette-unrelated")?)).await.unwrap(),Some(json!({"keep":true})));
    }
    app.shutdown().await;
}

#[tokio::test]
async fn fixed_palettes_and_system_roundtrip_version_two_without_aliasing_legacy_ids() {
    let (_temp,app)=fixture().await;
    let themes=["dark","light","day","day_blue","sakura","sunrise","lavender","night","night_green",
        "midnight_violet","deep_forest","ocean","rose_night","amoled","system"];
    for (index,theme) in themes.iter().enumerate() {
        let mut preferences=defaults();preferences["theme"]=json!(theme);
        preferences["incomingBubble"]=json!("#123456");preferences["outgoingBubble"]=json!("#654321");
        let saved=save(&app,&index.to_string(),preferences).await;assert_eq!(saved["ok"],true,"{theme}: {saved}");
        assert_eq!(saved["value"]["preferences"]["theme"],*theme);assert_eq!(get(&app).await["value"],saved["value"]);
        let stored:Value=serde_json::from_str(&raw(&app).await.unwrap()).unwrap();
        assert_eq!(stored["version"],2);assert_eq!(stored["theme"],*theme);assert_eq!(stored["revision"],index+1);
        assert_eq!(stored["incomingBubble"],"#123456");assert_eq!(stored["outgoingBubble"],"#654321");
    }
    app.shutdown().await;
}

#[tokio::test]
async fn palette_document_versions_duplicates_and_unknown_ids_fail_without_downgrade_or_write() {
    let (_temp,app)=fixture().await;
    let mut invalid=Vec::new();
    for (version,theme) in [(1,"night"),(1,"amoled"),(2,"future_palette"),(2,"Night"),(0,"dark"),(3,"dark")] {
        invalid.push(versioned(version,4,theme).to_string());
    }
    for version in [1,2] {
        let mut missing=versioned(version,4,"dark");missing.as_object_mut().unwrap().remove("outgoingBubble");invalid.push(missing.to_string());
        let mut extra=versioned(version,4,"dark");extra["tokens"]=json!({"surface":"#000000"});invalid.push(extra.to_string());
        let mut wrong=versioned(version,4,"dark");wrong["revision"]=json!("4");invalid.push(wrong.to_string());
        // Deserialize the original source, not a Value that erased duplicate keys.
        let raw=versioned(version,4,"dark").to_string();let prefix=&raw[..raw.len()-1];
        for field in ["\"version\":2","\"revision\":5","\"theme\":\"night\"","\"accent\":\"#123456\"",
            "\"incomingBubble\":null","\"outgoingBubble\":null","\"locale\":\"ru\""] {
            invalid.push(format!("{prefix},{field}}}"));
        }
    }
    let mut option = versioned(2, 4, "dark");
    option["markReadOnOpen"] = Value::Null;
    invalid.push(option.to_string());
    option["markReadOnOpen"] = json!(true);
    let valid = option.to_string();
    invalid.push(format!(r#"{},"markReadOnOpen":false}}"#, valid.strip_suffix('}').unwrap()));
    for encoded in invalid {
        set_raw(&app,&encoded).await;let mut events=app.subscribe();
        assert_eq!(get(&app).await["ok"],false,"{encoded}");
        assert_eq!(save(&app,"4",defaults()).await["ok"],false,"{encoded}");
        assert_eq!(raw(&app).await.as_deref(),Some(encoded.as_str()));assert_eq!(pref_events(&mut events),0);
    }
    app.shutdown().await;
}

#[tokio::test]
async fn notification_preferences_default_old_storage_but_reject_legacy_saves_without_resetting_choices() {
    let (_temp,app)=fixture().await;
    for version in [1,2] {
        let encoded=versioned(version,7,"dark").to_string();set_raw(&app,&encoded).await;
        let view=get(&app).await;
        assert_eq!(view["value"]["preferences"]["notifications"],defaults()["notifications"]);
        assert!(view["value"]["preferences"].get("markReadOnOpen").is_none());
        assert_eq!(raw(&app).await.as_deref(),Some(encoded.as_str()));
        let native=app.read(|db|notification_preferences(db.conn())).await.unwrap();
        assert_eq!(native,NotificationPreferences::default());
    }
    let mut disabled=defaults();
    disabled["notifications"]=json!({"enabled":false,"reactions":false,"sound":false,"excludedAccounts":["synthetic-account"]});
    let saved=save(&app,"7",disabled).await;assert_eq!(saved["ok"],true,"{saved}");
    let before=raw(&app).await;let mut events=app.subscribe();
    let mut legacy=defaults();legacy.as_object_mut().unwrap().remove("notifications");
    let result=save(&app,"8",legacy).await;assert_eq!(result["error"]["code"],"invalid_request","{result}");
    assert_eq!(raw(&app).await,before);assert_eq!(pref_events(&mut events),0);
    assert_eq!(get(&app).await["value"],saved["value"]);
    assert!(!app.read(|db|notification_preferences(db.conn())).await.unwrap().enabled);
    app.shutdown().await;
}

#[tokio::test]
async fn notification_choices_roundtrip_and_reject_invalid_or_oversized_exclusions_atomically() {
    let (_temp,app)=fixture().await;
    let mut preferences=defaults();
    preferences["notifications"]=json!({"enabled":false,"reactions":false,"sound":false,"excludedAccounts":["synthetic-account"]});
    let saved=save(&app,"0",preferences.clone()).await;assert_eq!(saved["ok"],true,"{saved}");
    assert_eq!(get(&app).await["value"]["preferences"],preferences);
    let native=app.read(|db|notification_preferences(db.conn())).await.unwrap();
    assert!(!native.enabled&&!native.reactions&&!native.sound);assert_eq!(native.excluded_accounts,["synthetic-account"]);
    let before=raw(&app).await;let mut events=app.subscribe();
    for bad in [json!(null),json!({}),json!({"enabled":true,"reactions":true,"sound":true,"excludedAccounts":[],"previews":true}),
        json!({"enabled":true,"reactions":true,"sound":"yes","excludedAccounts":[]}),
        json!({"enabled":true,"reactions":true,"sound":true,"excludedAccounts":[""]}),
        json!({"enabled":true,"reactions":true,"sound":true,"excludedAccounts":["same","same"]}),
        json!({"enabled":true,"reactions":true,"sound":true,"excludedAccounts":["я".repeat(129)]}),
        json!({"enabled":true,"reactions":true,"sound":true,"excludedAccounts":(0..65).map(|i|format!("account-{i}")).collect::<Vec<_>>()}),
        json!({"enabled":true,"reactions":true,"sound":true,"excludedAccounts":(0..64).map(|i|format!("{i:03}{}","x".repeat(253))).collect::<Vec<_>>()})] {
        preferences["notifications"]=bad;
        assert_eq!(save(&app,"1",preferences.clone()).await["error"]["code"],"invalid_request");
        assert_eq!(raw(&app).await,before);
    }
    assert_eq!(pref_events(&mut events),0);
    preferences["notifications"]=json!({"enabled":true,"reactions":true,"sound":true,"excludedAccounts":(0..64).map(|i|format!("account-{i}")).collect::<Vec<_>>()});
    assert_eq!(save(&app,"1",preferences).await["ok"],true);
    app.shutdown().await;
}

#[tokio::test]
async fn notification_schedule_and_mention_choice_survive_legacy_field_omission() {
    let (_temp, app) = fixture().await;
    let quiet = json!({"enabled":true,"start":"22:00","end":"08:00"});
    let mut preferences = defaults();
    let kinds = json!({"privateChats":false,"groups":true,"channels":false});
    preferences["notifications"]["chatKinds"] = kinds.clone();
    preferences["notifications"]["quietHours"] = quiet.clone();
    preferences["notifications"]["mentionMuted"] = json!(true);
    let saved = save(&app, "0", preferences).await;
    assert_eq!(saved["ok"], true, "{saved}");
    let mut legacy = defaults();
    legacy["notifications"]["sound"] = json!(false);
    let saved = save(&app, "1", legacy.clone()).await;
    assert_eq!(saved["ok"], true, "{saved}");
    assert_eq!(saved["value"]["preferences"]["notifications"]["quietHours"], quiet);
    assert_eq!(saved["value"]["preferences"]["notifications"]["chatKinds"], kinds);
    assert_eq!(saved["value"]["preferences"]["notifications"]["mentionMuted"], true);
    assert_eq!(saved["value"]["preferences"]["notifications"]["sound"], false);
    let stored = raw(&app).await;
    for (field, invalid) in [
        ("quietHours", json!(null)),
        ("quietHours", json!({"enabled":false,"start":"9:00","end":"10:00"})),
        ("quietHours", json!({"enabled":true,"start":"24:00","end":"08:00"})),
        ("quietHours", json!({"enabled":true,"start":"22:00","end":"08:00","zone":"local"})),
        ("chatKinds", json!(null)),
        ("chatKinds", json!({"privateChats":false,"groups":true})),
        ("chatKinds", json!({"privateChats":false,"groups":true,"channels":false,"unknown":true})),
        ("mentionMuted", json!(null)),
        ("mentionMuted", json!("true")),
    ] {
        let mut bad = legacy.clone();
        bad["notifications"][field] = invalid;
        assert_eq!(save(&app, "2", bad).await["error"]["code"], "invalid_request");
        assert_eq!(raw(&app).await, stored);
    }
    legacy["notifications"]["quietHours"] = json!({"enabled":false,"start":"22:00","end":"08:00"});
    let saved = save(&app, "2", legacy).await;
    assert_eq!(saved["value"]["preferences"]["notifications"]["quietHours"]["enabled"], false);
    assert_eq!(saved["value"]["preferences"]["notifications"]["mentionMuted"], true);
    app.shutdown().await;
}
