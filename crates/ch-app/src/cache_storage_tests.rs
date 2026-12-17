use super::*;
use crate::{cache_read::CacheRead, wire::Failure};
use ch_core::{
    host::MemorySecretStore,
    runtime::{CoreConfig, NewAccount},
};
use ch_db::types::{ConversationRow, MediaFileRow, MessageRow};
use std::fs::{self, File, FileTimes};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::time::SystemTime;

async fn fixture() -> App {
    fixture_with_shadow(false).await
}

async fn fixture_with_shadow(shadow_telegram: bool) -> App {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("профиль");
    for plugin in ["telegram", "max"] {
        let directory = root.join("bundled").join(plugin);
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join("plugin.json"),
            json!({
                "id":plugin,"name":"Synthetic cache","version":"0.0.1","api_version":"1.2.0",
                "entry":["python3","-I","-c","pass"],"brand_color":"#123456",
                "multi_account":true,"auth_methods":["none"],
            })
            .to_string(),
        )
        .unwrap();
    }
    if shadow_telegram {
        let shadow = root.join("plugins/telegram");
        fs::create_dir_all(&shadow).unwrap();
        fs::copy(
            root.join("bundled/telegram/plugin.json"),
            shadow.join("plugin.json"),
        )
        .unwrap();
    }
    let mut config = CoreConfig::new(root.as_path(), Arc::new(MemorySecretStore::new()));
    config.autostart = false;
    config.builtin_plugins_dir = Some(root.join("bundled"));
    let app = App::open(config, Some(temp)).await.unwrap();
    let worker = app.tasks.lock().await.cache.take().unwrap();
    worker.abort();
    let _ = worker.await;
    for (plugin, id) in [("telegram", "owner"), ("max", "other")] {
        app.core
            .accounts()
            .add(NewAccount::new(plugin).id(id).no_start())
            .await
            .unwrap();
        fs::create_dir_all(
            app.core
                .host()
                .config()
                .cache_dir(id)
                .join(producer_dir(plugin).unwrap()),
        )
        .unwrap();
    }
    app
}

fn cache_path(app: &App, account: &str, producer: &str, token: u8, suffix: &str) -> PathBuf {
    app.core
        .host()
        .config()
        .cache_dir(account)
        .join(producer)
        .join(format!("{token:032x}.{suffix}"))
}

fn make_file(path: &Path, len: u64, timestamp: u64) {
    let file = File::create(path).unwrap();
    file.set_len(len).unwrap();
    file.set_times(
        FileTimes::new().set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(timestamp)),
    )
    .unwrap();
}

fn index(conn: &Connection, path: &Path, account: &str, kind: &str, message: Option<i64>) {
    ch_db::upsert_media_file(
        conn,
        &MediaFileRow {
            path: path.to_str().unwrap().into(),
            account_id: account.into(),
            kind: kind.into(),
            message_id: message,
            // Intentionally unlike the actual size and modification time.
            bytes: Some(999),
            created_at: 99,
            last_access_at: 999,
            ..Default::default()
        },
    )
    .unwrap();
}

fn index_verified_download(conn: &Connection, data: &Path, path: &Path, account: &str, kind: &str) {
    let owner = ch_db::get_account(conn, account).unwrap().unwrap();
    let conversation = ch_db::conversation_rowid(conn, account, "verified")
        .unwrap()
        .unwrap_or_else(|| {
            ch_db::insert_conversation(
                conn,
                &ConversationRow {
                    account_id: account.into(),
                    chat_id: "verified".into(),
                    kind: "group".into(),
                    ..Default::default()
                },
            )
            .unwrap()
        });
    let row = ch_db::insert_message(
        conn,
        &MessageRow {
            conversation_id: conversation,
            message_id: path.file_name().unwrap().to_str().unwrap().into(),
            direction: "in".into(),
            ..Default::default()
        },
    )
    .unwrap();
    index(conn, path, account, kind, Some(row));
    let file = CacheFile::open_managed(data, path).unwrap();
    ch_db::set_setting(
        conn,
        &Provenance::key(path.to_str().unwrap()),
        &Provenance {
            account: account.into(),
            plugin: owner.plugin_id,
            owner_created_at: owner.created_at,
            kind: kind.into(),
            message: row,
            stamp: file.cache_stamp().0,
        },
    )
    .unwrap();
}

async fn get_usage(app: &App) -> Value {
    let reply = app
        .request(json!({"method":"getCacheUsage","params":{}}))
        .await;
    assert_eq!(reply["ok"], true, "{reply}");
    reply["value"].clone()
}

async fn clear(app: &App, category: &str) -> Value {
    let reply = app
        .request(json!({"method":"clearMediaCache","params":{"category": category}}))
        .await;
    assert_eq!(reply["ok"], true, "{reply}");
    reply["value"].clone()
}

#[tokio::test]
async fn usage_and_independent_clear_are_scoped_to_real_files_and_actual_readers() {
    let app = fixture().await;
    let tg = "telegram-media";
    let max = "max-media";
    let thumb = cache_path(&app, "owner", tg, 1, "jpg");
    let full = cache_path(&app, "owner", tg, 2, "bin");
    let avatar = cache_path(&app, "other", max, 3, "jpg");
    let other = cache_path(&app, "other", max, 4, "jpg");
    let symlinked = cache_path(&app, "owner", tg, 5, "bin");
    let hardlinked = cache_path(&app, "owner", tg, 6, "bin");
    let unindexed = cache_path(&app, "owner", tg, 7, "jpg");
    let state = app.core.host().config().state_dir("owner");
    fs::create_dir_all(&state).unwrap();
    let private = state.join("synthetic-session.bin");
    fs::write(&private, b"private synthetic marker").unwrap();
    symlink(&private, &symlinked).unwrap();
    fs::hard_link(&private, &hardlinked).unwrap();
    for (file, size) in [
        (&thumb, 31),
        (&full, 113),
        (&avatar, 127),
        (&other, 137),
        (&unindexed, 191),
    ] {
        make_file(file, size, 1);
    }
    let (a, b, c, d, e, f, g) = (
        thumb.clone(),
        full.clone(),
        avatar.clone(),
        other.clone(),
        private.clone(),
        symlinked.clone(),
        hardlinked.clone(),
    );
    let row = app
        .core
        .ingest()
        .with_ingest(move |ingest| {
            let conn = ingest.db().conn();
            let conversation = ch_db::insert_conversation(
                conn,
                &ConversationRow {
                    account_id: "owner".into(),
                    chat_id: "chat".into(),
                    kind: "group".into(),
                    ..Default::default()
                },
            )
            .unwrap();
            ch_db::insert_conversation(
                conn,
                &ConversationRow {
                    account_id: "other".into(),
                    chat_id: "chat".into(),
                    kind: "group".into(),
                    avatar_path: Some(c.to_str().unwrap().into()),
                    ..Default::default()
                },
            )
            .unwrap();
            let row = ch_db::insert_message(
                conn,
                &MessageRow {
                    conversation_id: conversation,
                    message_id: "message".into(),
                    direction: "in".into(),
                    media: Some(
                        serde_json::from_value(json!({"kind":"photo","path":b,"thumb_path":a}))
                            .unwrap(),
                    ),
                    ..Default::default()
                },
            )
            .unwrap();
            index(conn, &a, "owner", "thumb", Some(row));
            index(conn, &b, "owner", "full", Some(row));
            index(conn, &c, "other", "avatar", None);
            // A producer pathname on the other account is not owned by this row.
            index(conn, &d, "owner", "avatar", None);
            for unsafe_path in [&e, &f, &g] {
                index(conn, unsafe_path, "owner", "full", None);
            }
            row
        })
        .await
        .unwrap();

    let usage = get_usage(&app).await;
    assert_eq!(usage["thumbnailsBytes"], "31");
    assert_eq!(usage["downloadsBytes"], "113");
    assert_eq!(usage["profilePhotosBytes"], "127");
    assert_eq!(usage["totalBytes"], "271");
    assert_eq!(usage["folders"].as_array().unwrap().len(), 2);
    assert!(
        !usage
            .to_string()
            .contains(app.core.data_dir().to_str().unwrap())
    );
    assert_eq!(
        app.request(
            json!({"method":"clearMediaCache","params":{"category":"downloads","path":private}})
        )
        .await["error"]["code"],
        "invalid_request"
    );

    let reader = CacheRead::open(
        &app.core,
        (app._lock.clone(), app._demo.clone()),
        &app.core.host().config().cache_dir("owner"),
        &full,
    )
    .unwrap();
    assert_eq!(clear(&app, "thumbnails").await["thumbnailsBytes"], "0");
    assert!(!thumb.exists());
    let refused = clear(&app, "downloads").await;
    assert_eq!(refused["remaining"], 1);
    assert_eq!(refused["downloadsBytes"], "113");
    assert!(reader.file.check_unchanged().is_ok());
    drop(reader);

    assert_eq!(clear(&app, "downloads").await["downloadsBytes"], "0");
    assert!(!full.exists());
    let media = app
        .read(move |db| {
            Ok(ch_db::get_message_by_id(db.conn(), row)?
                .unwrap()
                .media
                .unwrap())
        })
        .await
        .unwrap();
    assert!(media.path.is_none() && media.thumb_path.is_none());
    assert_eq!(clear(&app, "profilePhotos").await["totalBytes"], "0");
    assert!(!avatar.exists());
    assert!(other.exists() && unindexed.exists());
    assert!(symlinked.is_symlink() && hardlinked.exists());
    assert_eq!(fs::read(&private).unwrap(), b"private synthetic marker");
    let folder = app.capture_cache_folder("owner").await.unwrap();
    assert!(app.show_cache_folder(&folder, |path| assert_eq!(
        path,
        app.core.host().config().cache_dir("owner")
    )));
    let cached = app.core.host().config().cache_dir("owner");
    fs::rename(&cached, cached.with_extension("previous")).unwrap();
    symlink(state, &cached).unwrap();
    assert!(!app.show_cache_folder(&folder, |_| panic!("replaced cache root was revealed")));
    drop(folder);
    assert!(app.capture_cache_folder("owner/state").await.is_none());
    app.shutdown().await;
}

#[tokio::test]
async fn persisted_cache_limit_evicts_oldest_download_across_accounts_and_zero_disables_it() {
    let app = fixture().await;
    let older = cache_path(&app, "other", "max-media", 1, "mp4");
    let newer = cache_path(&app, "owner", "telegram-media", 2, "bin");
    let thumb = cache_path(&app, "owner", "telegram-media", 3, "jpg");
    for (file, age) in [(&older, 1), (&newer, 2), (&thumb, 0)] {
        make_file(file, 620 * 1024, age);
    }
    let data = app.core.data_dir().to_owned();
    let (old, new, t) = (older.clone(), newer.clone(), thumb.clone());
    app.core
        .ingest()
        .with_ingest(move |ingest| {
            let conn = ingest.db().conn();
            index_verified_download(
                conn,
                &data,
                &old,
                "other",
                &format!("attachment:{}", "a".repeat(64)),
            );
            index_verified_download(conn, &data, &new, "owner", "full");
            index(conn, &t, "owner", "thumb", None);
        })
        .await
        .unwrap();
    assert_eq!(
        app.read(|db| preferences::media_cache_mib(db.conn()))
            .await
            .unwrap(),
        512
    );
    let mut preferences = app
        .request(json!({"method":"getAppPreferences","params":{}}))
        .await["value"]["preferences"]
        .clone();
    preferences["mediaCacheMiB"] = json!(0);
    let save = |revision, prefs| json!({"method":"saveAppPreferences","params":{"expectedRevision":revision,"preferences":prefs}});
    assert_eq!(
        app.request(save("0", preferences.clone())).await["ok"],
        true
    );
    let enforce = || {
        app.cache_storage
            .work(Operation::Enforce, None, &app.media.downloads)
    };
    assert!(!enforce().await.unwrap().1);
    assert!(older.exists() && newer.exists() && thumb.exists());
    preferences["mediaCacheMiB"] = json!(100_001);
    assert_eq!(
        app.request(save("1", preferences.clone())).await["error"]["code"],
        "invalid_request"
    );
    preferences["mediaCacheMiB"] = json!(1);
    assert_eq!(app.request(save("1", preferences)).await["ok"], true);
    let transfer = app.media.downloads.try_acquire().unwrap();
    assert!(enforce().await.unwrap().1);
    assert!(older.exists() && newer.exists());
    drop(transfer);
    let read = CacheRead::open(
        &app.core,
        (app._lock.clone(), app._demo.clone()),
        &app.core.host().config().cache_dir("other"),
        &older,
    )
    .unwrap();
    assert!(enforce().await.unwrap().1);
    assert!(older.exists() && newer.exists());
    drop(read);
    assert!(!enforce().await.unwrap().1);
    assert!(!older.exists() && newer.exists() && thumb.exists());
    let persisted = app
        .request(json!({"method":"getAppPreferences","params":{}}))
        .await;
    assert_eq!(persisted["value"]["preferences"]["mediaCacheMiB"], 1);
    app.shutdown().await;
}

#[tokio::test]
async fn read_waits_for_maintenance_and_honors_cancellation() {
    let app = fixture().await;
    let slot = app.cache_storage.slot.clone().try_acquire_owned().unwrap();
    let mut read = std::pin::pin!(app.cache_usage(None, CancellationToken::new()));
    assert!(
        tokio::time::timeout(Duration::from_millis(25), &mut read)
            .await
            .is_err()
    );
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    assert!(matches!(
        app.cache_usage(None, cancelled).await,
        Err(Failure::Unavailable)
    ));
    drop(slot);
    assert_eq!(read.await.unwrap()["totalBytes"], "0");
    app.shutdown().await;
}

#[tokio::test]
async fn telegram_extra_usage_counts_only_private_cache_files_once() {
    let app = fixture().await;
    let root = app
        .core
        .host()
        .config()
        .cache_dir("owner")
        .join("telegram-media");
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    let shaped = |id, suffix| root.join(format!("000000000000400080000000{id:08x}.{suffix}"));
    let gallery = shaped(1, "jpg");
    let sticker = shaped(2, "webm");
    let indexed = shaped(3, "jpg");
    let wrong_suffix = shaped(4, "txt");
    let unsafe_permissions = shaped(5, "png");
    let unsupported_index_kind = shaped(6, "webp");
    let outside = root.parent().unwrap().join("unrelated");
    let unknown = root.join("notes.jpg");
    for (path, size) in [
        (&gallery, 19),
        (&sticker, 23),
        (&indexed, 31),
        (&wrong_suffix, 41),
        (&unsafe_permissions, 43),
        (&unsupported_index_kind, 47),
        (&outside, 53),
        (&unknown, 59),
    ] {
        make_file(path, size, 1);
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    fs::set_permissions(&unsafe_permissions, fs::Permissions::from_mode(0o644)).unwrap();
    let symlinked = shaped(7, "jpg");
    let hardlinked = shaped(8, "jpg");
    symlink(&outside, &symlinked).unwrap();
    fs::hard_link(&outside, &hardlinked).unwrap();
    let indexed_path = indexed.clone();
    app.core
        .ingest()
        .with_ingest(move |ingest| {
            let conn = ingest.db().conn();
            index(conn, &indexed_path, "owner", "thumb", None);
            index(conn, &unsupported_index_kind, "owner", "unknown", None);
        })
        .await
        .unwrap();

    let usage = get_usage(&app).await;
    assert_eq!(usage["thumbnailsBytes"], "31");
    assert_eq!(usage["totalBytes"], "73");
    let cleared = clear(&app, "thumbnails").await;
    assert_eq!(cleared["thumbnailsBytes"], "0");
    assert_eq!(cleared["totalBytes"], "42");
    assert!(!indexed.exists());
    for path in [
        gallery,
        sticker,
        wrong_suffix,
        unsafe_permissions,
        outside,
        unknown,
        symlinked,
        hardlinked,
    ] {
        assert!(path.exists());
    }
    app.shutdown().await;
}

#[tokio::test]
async fn unrelated_index_rows_and_multiple_eligible_pages_do_not_block_clear_or_cap() {
    let app = fixture().await;
    let root = app
        .core
        .host()
        .config()
        .cache_dir("owner")
        .join("telegram-media");
    let thumbnails: Vec<_> = (0..PAGE_SIZE + 3)
        .map(|id| root.join(format!("{id:032x}.jpg")))
        .collect();
    for path in &thumbnails {
        make_file(path, 1, 1);
    }
    let old = root.join(format!("{:032x}.bin", PAGE_SIZE + 4));
    let recent = root.join(format!("{:032x}.bin", 0));
    make_file(&old, 620 * 1024, 1);
    make_file(&recent, 620 * 1024, 2);
    let paths = thumbnails.clone();
    let data = app.core.data_dir().to_owned();
    let (a, b) = (old.clone(), recent.clone());
    app.core
        .ingest()
        .with_ingest(move |ingest| {
            let conn = ingest.db().conn();
            conn.execute(
                "WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM seq WHERE n<100001)
             INSERT INTO media_file(path, account_id, kind, created_at, last_access_at)
             SELECT printf('%s/%032x.bin', ?1, n+1000), 'owner', 'other', 0, 0 FROM seq",
                [root.to_str().unwrap()],
            )
            .unwrap();
            for path in paths {
                index(conn, &path, "owner", "thumb", None);
            }
            for id in 1..PAGE_SIZE + 3 {
                index(
                    conn,
                    &root.join(format!("{id:032x}.bin")),
                    "owner",
                    "full",
                    None,
                );
            }
            index_verified_download(conn, &data, &a, "owner", "full");
            index_verified_download(conn, &data, &b, "owner", "full");
        })
        .await
        .unwrap();
    let usage = get_usage(&app).await;
    assert_eq!(usage["thumbnailsBytes"], (PAGE_SIZE + 3).to_string());
    assert_eq!(usage["downloadsBytes"], (1240 * 1024).to_string());
    assert_eq!(clear(&app, "thumbnails").await["thumbnailsBytes"], "0");
    assert!(thumbnails.iter().all(|path| !path.exists()));
    assert!(old.exists() && recent.exists());
    let mut preferences = app
        .request(json!({"method":"getAppPreferences","params":{}}))
        .await["value"]["preferences"]
        .clone();
    preferences["mediaCacheMiB"] = json!(1);
    let saved = app.request(json!({
        "method":"saveAppPreferences","params":{"expectedRevision":"0","preferences":preferences}
    })).await;
    assert_eq!(saved["ok"], true);
    assert!(
        !app.cache_storage
            .work(Operation::Enforce, None, &app.media.downloads)
            .await
            .unwrap()
            .1
    );
    assert!(!old.exists() && recent.exists());
    app.shutdown().await;
}

#[tokio::test]
async fn committed_detach_and_quarantine_reconcile_exact_file_after_interruption() {
    let app = fixture().await;
    let data = app.core.data_dir().to_owned();
    let original = cache_path(&app, "owner", "telegram-media", 1, "bin");
    make_file(&original, 23, 1);
    let source = CacheFile::open_managed(&data, &original).unwrap();
    source.lock_exclusive().unwrap();
    let token = "a".repeat(32);
    let quarantine = CacheQuarantine::open(&data, &original, &token, true).unwrap();
    let owner = app.core.accounts().get("owner").await.unwrap().unwrap();
    let record = Eviction {
        plugin: owner.plugin_id,
        owner_created_at: owner.created_at,
        kind: "full".into(),
        message: None,
        stamp: source.cache_stamp().0,
        token,
        directories: quarantine.identity(),
    };
    let path = original.clone();
    app.core
        .ingest()
        .with_ingest(move |ingest| {
            let db = ingest.db();
            let _durable = DurableWrites::new(db.conn()).unwrap();
            let tx = db.transaction().unwrap();
            index(&tx, &path, "owner", "full", None);
            ch_db::set_setting(
                &tx,
                &format!("{EVICTION_KEY_PREFIX}{}", path.display()),
                &record,
            )
            .unwrap();
            tx.commit().unwrap();
        })
        .await
        .unwrap();
    drop(quarantine.stage(&data, &source).unwrap());
    drop(source);
    assert!(!original.exists());
    assert_eq!(get_usage(&app).await["downloadsBytes"], "23");
    let cleared = clear(&app, "downloads").await;
    assert_eq!(cleared["remaining"], 0);
    assert_eq!(cleared["downloadsBytes"], "0");
    assert!(matches!(
        quarantine.file(&data),
        Err(CacheFileError::Missing)
    ));
    assert!(
        app.read(move |db| Ok(ch_db::get_setting::<Eviction>(
            db.conn(),
            &format!("{EVICTION_KEY_PREFIX}{}", original.display())
        )?
        .is_none()))
            .await
            .unwrap()
    );
    app.shutdown().await;
}

#[tokio::test]
async fn shadowed_bundled_writer_keeps_its_cache_counted_without_removing_it() {
    let app = fixture_with_shadow(true).await;
    assert!(!app.core.host().plugin("telegram").unwrap().info.builtin);
    let path = cache_path(&app, "owner", "telegram-media", 1, "bin");
    make_file(&path, 12, 1);
    let index_path = path.clone();
    app.core
        .ingest()
        .with_ingest(move |ingest| index(ingest.db().conn(), &index_path, "owner", "full", None))
        .await
        .unwrap();
    assert_eq!(get_usage(&app).await["downloadsBytes"], "12");
    let refused = clear(&app, "downloads").await;
    assert_eq!(refused["remaining"], 1);
    assert_eq!(refused["downloadsBytes"], "12");
    assert!(path.exists());
    app.shutdown().await;
}

#[tokio::test]
async fn interrupted_eviction_restores_a_quarantined_replacement_without_unlinking_it() {
    let app = fixture().await;
    let data = app.core.data_dir().to_owned();
    let original = cache_path(&app, "owner", "telegram-media", 1, "bin");
    make_file(&original, 23, 1);
    let source = CacheFile::open_managed(&data, &original).unwrap();
    source.lock_exclusive().unwrap();
    let token = "b".repeat(32);
    let quarantine = CacheQuarantine::open(&data, &original, &token, true).unwrap();
    let owner = app.core.accounts().get("owner").await.unwrap().unwrap();
    let quarantined = original
        .parent()
        .unwrap()
        .join(".ch-cache-eviction")
        .join(&token);
    let kept = quarantined.with_extension("synthetic-original");
    let record = Eviction {
        plugin: owner.plugin_id,
        owner_created_at: owner.created_at,
        kind: "full".into(),
        message: None,
        stamp: source.cache_stamp().0,
        token,
        directories: quarantine.identity(),
    };
    let path = original.clone();
    app.core
        .ingest()
        .with_ingest(move |ingest| {
            let db = ingest.db();
            let _durable = DurableWrites::new(db.conn()).unwrap();
            let tx = db.transaction().unwrap();
            index(&tx, &path, "owner", "full", None);
            ch_db::set_setting(
                &tx,
                &format!("{EVICTION_KEY_PREFIX}{}", path.display()),
                &record,
            )
            .unwrap();
            tx.commit().unwrap();
        })
        .await
        .unwrap();
    drop(quarantine.stage(&data, &source).unwrap());
    // Simulate an interrupted move that reached the quarantine with a different
    // file at the inspected name. The exact persisted inode survives separately.
    fs::rename(&quarantined, &kept).unwrap();
    fs::write(&quarantined, b"synthetic replacement").unwrap();
    drop(source);
    let view = clear(&app, "downloads").await;
    assert_eq!(view["remaining"], 1);
    assert_eq!(fs::read(&original).unwrap(), b"synthetic replacement");
    assert_eq!(fs::metadata(kept).unwrap().len(), 23);
    assert!(!quarantined.exists());
    assert_eq!(clear(&app, "downloads").await["remaining"], 1);
    assert_eq!(fs::read(&original).unwrap(), b"synthetic replacement");
    app.shutdown().await;
}

async fn stage_recovery(app: &App, original: &Path, kind: &str, token: &str) -> CacheQuarantine {
    let data = app.core.data_dir();
    make_file(original, 23, 1);
    let source = CacheFile::open_managed(data, original).unwrap();
    source.lock_exclusive().unwrap();
    let quarantine = CacheQuarantine::open(data, original, token, true).unwrap();
    let owner = app.core.accounts().get("owner").await.unwrap().unwrap();
    let record = Eviction {
        plugin: owner.plugin_id,
        owner_created_at: owner.created_at,
        kind: kind.into(),
        message: None,
        stamp: source.cache_stamp().0,
        token: token.to_owned(),
        directories: quarantine.identity(),
    };
    let path = original.to_owned();
    app.core
        .ingest()
        .with_ingest(move |ingest| {
            let db = ingest.db();
            let _durable = DurableWrites::new(db.conn()).unwrap();
            let tx = db.transaction().unwrap();
            index(&tx, &path, "owner", &record.kind, None);
            ch_db::set_setting(
                &tx,
                &format!("{EVICTION_KEY_PREFIX}{}", path.display()),
                &record,
            )
            .unwrap();
            tx.commit().unwrap();
        })
        .await
        .unwrap();
    drop(quarantine.stage(data, &source).unwrap());
    quarantine
}

#[tokio::test]
async fn maintenance_recovers_every_category_at_an_unlimited_cap() {
    let app = fixture().await;
    let mut prefs = app
        .request(json!({"method":"getAppPreferences","params":{}}))
        .await["value"]["preferences"]
        .clone();
    prefs["mediaCacheMiB"] = json!(0);
    assert_eq!(app.request(json!({"method":"saveAppPreferences","params":{"expectedRevision":"0","preferences":prefs}})).await["ok"], true);
    let mut quarantine = Vec::new();
    for (id, kind, suffix) in [
        (1, "full", "bin"),
        (2, "thumb", "jpg"),
        (3, "avatar", "jpg"),
    ] {
        let original = cache_path(&app, "owner", "telegram-media", id, suffix);
        quarantine.push(stage_recovery(&app, &original, kind, &format!("{id:032x}")).await);
    }
    assert_eq!(get_usage(&app).await["totalBytes"], "69");
    assert!(
        !app.cache_storage
            .work(Operation::Enforce, None, &app.media.downloads)
            .await
            .unwrap()
            .1
    );
    assert_eq!(get_usage(&app).await["totalBytes"], "0");
    assert!(quarantine.iter().all(|moved| matches!(
        moved.file(app.core.data_dir()),
        Err(CacheFileError::Missing)
    )));
    app.shutdown().await;
}

#[tokio::test]
async fn recovery_invalidates_a_completed_entry_even_if_later_cap_read_fails() {
    let app = fixture().await;
    let path = cache_path(&app, "owner", "telegram-media", 1, "jpg");
    let moved = stage_recovery(&app, &path, "avatar", &"1".repeat(32)).await;
    app.core
        .ingest()
        .with_ingest(|ingest| {
            ch_db::set_setting(
                ingest.db().conn(),
                "app.preferences.v1",
                &json!({"version":999}),
            )
            .unwrap();
        })
        .await
        .unwrap();
    let mut events = app.changes.subscribe();
    assert!(
        app.cache_storage
            .work(Operation::Enforce, None, &app.media.downloads)
            .await
            .is_err()
    );
    let mut account_seen = false;
    let mut cache_seen = false;
    while let Ok(event) = events.try_recv() {
        account_seen |=
            matches!(&event, Invalidation::Account { account_id } if account_id == "owner");
        cache_seen |= matches!(event, Invalidation::CacheStorage);
    }
    assert!(account_seen && cache_seen);
    assert!(matches!(
        moved.file(app.core.data_dir()),
        Err(CacheFileError::Missing)
    ));
    app.shutdown().await;
}

#[tokio::test]
async fn bundled_takes_over_shadow_without_inheriting_historical_automatic_eviction_authority() {
    let app = fixture_with_shadow(true).await;
    assert!(!app.core.host().bundled_cache_writer("telegram"));
    let historical = cache_path(&app, "owner", "telegram-media", 1, "bin");
    make_file(&historical, 2 * MIB, 1);
    let old = historical.clone();
    app.core
        .ingest()
        .with_ingest(move |ingest| index(ingest.db().conn(), &old, "owner", "full", None))
        .await
        .unwrap();
    let data = app.core.data_dir().to_owned();
    fs::rename(
        data.join("plugins/telegram"),
        data.join("superseded-shadow"),
    )
    .unwrap();
    app.core.host().rescan();
    assert!(app.core.host().bundled_cache_writer("telegram"));
    let mut prefs = app
        .request(json!({"method":"getAppPreferences","params":{}}))
        .await["value"]["preferences"]
        .clone();
    prefs["mediaCacheMiB"] = json!(1);
    assert_eq!(app.request(json!({"method":"saveAppPreferences","params":{"expectedRevision":"0","preferences":prefs}})).await["ok"], true);
    assert!(
        !app.cache_storage
            .work(Operation::Enforce, None, &app.media.downloads)
            .await
            .unwrap()
            .1
    );
    assert!(historical.exists());
    let valid = cache_path(&app, "owner", "telegram-media", 2, "bin");
    let mutated = cache_path(&app, "owner", "telegram-media", 3, "bin");
    for path in [&valid, &mutated] {
        make_file(path, 2 * MIB, 2);
    }
    let a = valid.clone();
    let b = mutated.clone();
    app.core
        .ingest()
        .with_ingest(move |ingest| {
            index_verified_download(ingest.db().conn(), &data, &a, "owner", "full");
            index_verified_download(ingest.db().conn(), &data, &b, "owner", "full");
        })
        .await
        .unwrap();
    make_file(&mutated, 2 * MIB, 3);
    assert!(
        !app.cache_storage
            .work(Operation::Enforce, None, &app.media.downloads)
            .await
            .unwrap()
            .1
    );
    assert!(!valid.exists());
    assert!(historical.exists() && mutated.exists());
    assert_eq!(clear(&app, "downloads").await["remaining"], 0);
    assert!(!historical.exists() && !mutated.exists());
    app.shutdown().await;
}

#[test]
fn archive_download_requires_original_bytes_reference_and_bundled_inode() {
    use ch_db::backup::archive::CacheProducer;
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    let cache = data.join("accounts/owner/cache/telegram-media");
    fs::create_dir_all(&cache).unwrap();
    let path = cache.join("11111111111141118111111111111111.bin");
    fs::write(&path, b"old bytes").unwrap();
    let conn = Db::open_in_memory().unwrap();
    let conn = conn.conn();
    conn.execute_batch(
        "INSERT INTO plugin(plugin_id,name,first_seen_at,last_seen_at) VALUES ('telegram','Fixture',0,0);
         INSERT INTO account(account_id,plugin_id,created_at,updated_at) VALUES ('owner','telegram',1,1);
         INSERT INTO conversation(id,account_id,chat_id,kind,created_at,updated_at) VALUES (1,'owner','chat','group',0,0);
         INSERT INTO message(id,conversation_id,message_id,direction,sent_at,created_at,updated_at)
            VALUES (1,1,'10','out',0,0,0);",
    ).unwrap();
    let source = path.to_str().unwrap();
    conn.execute(
        "UPDATE message SET media_json=json_object('kind','document','path',?1) WHERE id=1",
        [source],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO media_file(path,account_id,kind,message_id,bytes,created_at,last_access_at)
         VALUES (?1,'owner','full',1,9,0,0)",
        [source],
    )
    .unwrap();
    let original = CacheFile::open_managed(data, &path).unwrap();
    let owner = ch_db::get_account(conn, "owner").unwrap().unwrap();
    let key = Provenance::key(source);
    ch_db::set_setting(
        conn,
        &key,
        &Provenance {
            account: "owner".into(),
            plugin: "telegram".into(),
            owner_created_at: 1,
            kind: "full".into(),
            message: 1,
            stamp: original.cache_stamp().0,
        },
    )
    .unwrap();
    let proof: String = conn
        .query_row(
            "SELECT value_json FROM settings WHERE key=?1",
            [&key],
            |r| r.get(0),
        )
        .unwrap();
    let mut candidate = CacheCandidate {
        account: "owner".into(),
        account_created: 1,
        producer: CacheProducer::Telegram,
        source: path.clone(),
        kind: "full".into(),
        message: Some(1),
        indexed_bytes: Some(9),
        provenance: Some(proof),
    };
    assert!(archive_file_current(conn, &owner, &candidate, &original));
    candidate.indexed_bytes = Some(8);
    assert!(!archive_file_current(conn, &owner, &candidate, &original));
    candidate.indexed_bytes = Some(9);
    conn.execute("UPDATE media_file SET bytes=8", []).unwrap();
    assert!(!archive_file_current(conn, &owner, &candidate, &original));
    conn.execute("UPDATE media_file SET bytes=9", []).unwrap();

    let substitute = cache.join("replacement.bin");
    fs::write(&substitute, b"new bytes").unwrap();
    fs::rename(&substitute, &path).unwrap();
    let substituted = CacheFile::open_managed(data, &path).unwrap();
    assert!(candidate.matches_bytes(substituted.metadata().byte_len));
    assert!(candidate.matches_current_index(conn).unwrap());
    assert!(!archive_file_current(
        conn,
        &owner,
        &candidate,
        &substituted
    ));
}
