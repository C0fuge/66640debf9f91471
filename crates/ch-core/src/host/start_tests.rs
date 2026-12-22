//! Real issuer observations with the actual Pending/resolve/failure machinery.
//! The bounded writer channel records frames; it never gives file or OS authority.
use super::*;
use crate::{host::{MemorySecretStore, NullSink}, runtime::{Core, CoreConfig, NewAccount}};

async fn fixture() -> (tempfile::TempDir, Core) {
    let temp = tempfile::tempdir().unwrap(); let plugin = temp.path().join("plugins/fixture");
    std::fs::create_dir_all(&plugin).unwrap();
    std::fs::write(plugin.join("plugin.json"), serde_json::json!({"id":"fixture","name":"Fixture",
        "version":"0.0.1","api_version":"1.2.0","entry":["python3","-I","-c","pass"],
        "brand_color":"#123456","multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
    let mut config = CoreConfig::new(temp.path(), Arc::new(MemorySecretStore::new())); config.autostart = false;
    config.builtin_plugins_dir = Some(temp.path().join("bundled"));
    config.host.timeout_scale = 0.02;
    let core = Core::open(config).await.unwrap();
    core.accounts().add(NewAccount::new("fixture").id("owner").no_start()).await.unwrap();
    (temp, core)
}

fn connection(registry: &Arc<Registry>) -> (Arc<Conn>, mpsc::Receiver<Out>) {
    let (writer, frames) = mpsc::channel(16);
    (Arc::new(Conn { leave_work:Mutex::default(),leave_read_ids:Mutex::default(),leave_support_raw:AtomicBool::new(false),own_profile_work:Mutex::default(),own_profile_read_ids:Mutex::default(),own_profile_support_raw:AtomicBool::new(false),folder_rules_work:Mutex::default(),sign_out_work:Mutex::default(),sign_out_calls:Mutex::default(),folder_rules_read_ids:Mutex::default(),sign_out_read_ids:Mutex::default(),folder_rules_support_raw:AtomicBool::new(false),sign_out_support_raw:AtomicBool::new(false),pinned_order_work:Mutex::default(),pinned_order_read_ids:Mutex::default(),pinned_order_support_raw:AtomicBool::new(false),profile_photo_work:Mutex::default(),profile_photo_reads:Mutex::default(),profile_photo_support_raw:AtomicBool::new(false), ordinary_send_work:Mutex::default(),clear_work:Mutex::default(),clear_read_ids:Mutex::default(),clear_support_raw:AtomicBool::new(false),join_work:Mutex::default(),join_support_raw:AtomicBool::new(false),creation_work:Mutex::default(),creation_support_raw:AtomicBool::new(false),photo_work:Mutex::default(),photo_jobs:None,photo_callback_timeout:Duration::from_secs(30),photo_support_raw:AtomicBool::new(false),late:Mutex::default(),producer:None,plugin_id: "fixture".into(), identity: Arc::new(()), registry: Arc::downgrade(registry), origins: None, pending: Mutex::default(), writer,
        ping_misses: AtomicU32::new(0), stalled: AtomicBool::new(false), initialized: AtomicBool::new(true) }), frames)
}

fn owned_connection(registry: &Arc<Registry>) -> (Arc<Conn>, mpsc::Receiver<Out>) {
    let (mut conn, frames) = connection(registry);
    Arc::get_mut(&mut conn).unwrap().origins = Some(super::super::origins::Origins::new());
    (conn, frames)
}

fn supervisor(core: &Core, registry: Arc<Registry>) -> Supervisor {
    let (_send, rx) = mpsc::channel(1);
    Supervisor { plugin_id: "fixture".into(), info: core.host().plugin("fixture").unwrap().info,
        config: Arc::new(core.host().config().clone()), registry, sink: Arc::new(NullSink),
        secrets: Arc::new(MemorySecretStore::new()), source_inputs: None, photo_jobs:None,directories: None, owned_sink: None, rx, failures: 0, last_failure: String::new() }
}

#[tokio::test]
async fn actual_writer_boundary_rechecks_pending_quarantined_and_closed_source_admission() {
    let (_temp,core)=fixture().await;
    let registry=core.host().test_registry();
    let (conn,mut frames)=connection(&registry);
    let mut sup=supervisor(&core,registry);
    let sources=core.managed_sources();
    sup.source_inputs=Some(sources.owner_barriers());
    // Construct the frame before reserving, as with a previously queued Call.
    let params=serde_json::json!({"account_id":"owner","path":"/synthetic/input"});
    let frame=encode(&Request::new(17,"messages.send_file",&params)).unwrap();
    let observed=core.accounts().storage_binding_for("owner").await.unwrap().observation();
    let mut reservation=sources.reserve(observed.clone(),"pending-stage".into()).unwrap();
    assert!(sup.queue_call(&conn,"messages.send_file",&params,frame.clone(),None).is_err());
    assert!(matches!(frames.try_recv(),Err(mpsc::error::TryRecvError::Empty)));
    // Clearing a pending reservation never grants an unobserved file input.
    reservation.no_new_source();drop(reservation);
    assert!(sup.queue_call(&conn,"messages.send_file",&params,frame.clone(),None).is_err());
    assert!(matches!(frames.try_recv(),Err(mpsc::error::TryRecvError::Empty)));
    // Text remains an independent positive control. The separate actual external
    // frame test exercises a genuine catalog observation and original native run.
    let text=serde_json::json!({"account_id":"owner","text":"synthetic text"});
    assert!(sup.queue_call(&conn,"messages.edit",&text,encode(&Request::new(18,"messages.edit",&text)).unwrap(),None).unwrap());
    assert!(matches!(frames.try_recv(),Ok(Out::TrackedFrame(_,_))));
    let mut reservation=sources.reserve(observed,"unknown-stage".into()).unwrap();
    reservation.quarantine(None);drop(reservation);
    assert!(sup.queue_call(&conn,"messages.send_file",&params,frame,None).is_err());
    assert!(matches!(frames.try_recv(),Err(mpsc::error::TryRecvError::Empty)));
    sources.close();
    let params=serde_json::json!({"photo_path":"/synthetic/other"});
    assert!(sup.queue_call(&conn,"profile.update",&params,vec![b'\n'],None).is_err());
    assert!(matches!(frames.try_recv(),Err(mpsc::error::TryRecvError::Empty)));
    core.shutdown().await;
}

fn finish(kind: &str, core: &Core, registry: &Arc<Registry>, conn: &Arc<Conn>, id: i64) {
    match kind {
        "success" => resolve(conn, registry, RequestId::Number(id), Ok(serde_json::json!({}))),
        "error" => resolve(conn, registry, RequestId::Number(id), Err(ErrorObject::new(ErrorCode::Internal, "synthetic refusal"))),
        "fail_all" => conn.fail_all(registry, "synthetic old process end"),
        "sweep" => {
            conn.pending().get_mut(&id).unwrap().deadline = Instant::now() - Duration::from_secs(1);
            let _ = supervisor(core, registry.clone()).sweep(conn);
        },
        _ => unreachable!(),
    }
}

#[tokio::test]
async fn old_start_success_error_process_end_and_timeout_cannot_adopt_newer_record_or_create_missing_one() {
    for kind in ["success", "error", "fail_all", "sweep"] {
        let (_temp, core) = fixture().await;
        let registry = core.host().test_registry();
        let old = core.host().capture_start("fixture", "owner").await.unwrap();
        assert!(registry.set_start("fixture", "owner", AccountSpec::default(), &old));
        registry.update_start("fixture", "owner", &old, true, |record| { record.info.phase = AccountPhase::Starting; });
        let (conn, mut frames) = connection(&registry);
        let (id, result) = conn.request(PendingKind::AccountStart("owner".into(), old.clone(), false), "account.start",
            serde_json::json!({}), Duration::from_secs(1), None, &conn).unwrap();
        assert!(matches!(frames.try_recv(), Ok(Out::TrackedFrame(_,_))));
        let fresh = core.host().capture_start("fixture", "owner").await.unwrap();
        assert!(!old.same(&fresh)); // Even the same live owner needs exact queued request identity.
        assert!(registry.set_start("fixture", "owner", AccountSpec::default(), &fresh));
        registry.update_start("fixture", "owner", &fresh, true, |record| {
            record.info.phase = AccountPhase::Stopped; record.info.wanted = true; record.info.detail = Some("replacement".into());
        });
        let before = registry.lock().get("fixture").unwrap().accounts["owner"].info.clone();
        let mut changes = registry.changes.subscribe();
        finish(kind, &core, &registry, &conn, id);
        let _ = tokio::time::timeout(Duration::from_secs(5), result).await.unwrap().unwrap();
        assert_eq!(registry.lock().get("fixture").unwrap().accounts["owner"].info, before);
        assert!(matches!(changes.try_recv(), Err(broadcast::error::TryRecvError::Empty)));

        // This synthetic lifecycle exposure now correctly refuses deletion.
        // Its genuine controlled refusal/rearm still permanently revokes the
        // exact old observation without changing the persisted owner metadata.
        let owner = old.owner.as_ref().unwrap().observed.clone();
        assert!(matches!(core.accounts().remove("owner").await, Err(crate::runtime::RuntimeError::SourceInUse)));
        assert_eq!(core.accounts().get("owner").await.unwrap().unwrap().created_at, owner.owner().created_at);
        assert!(!old.live());
        let (id, result) = conn.request(PendingKind::AccountStart("owner".into(), old.clone(), false), "account.start",
            serde_json::json!({}), Duration::from_secs(1), None, &conn).unwrap();
        // Fault-inject missing local metadata AFTER the real synthetic frame
        // was queued. The stale callback must not manufacture a replacement.
        registry.lock().get_mut("fixture").unwrap().accounts.remove("owner");
        let mut changes = registry.changes.subscribe();
        finish(kind, &core, &registry, &conn, id);
        let _ = tokio::time::timeout(Duration::from_secs(5), result).await.unwrap().unwrap();
        assert!(!registry.lock().get("fixture").unwrap().accounts.contains_key("owner"));
        assert!(matches!(changes.try_recv(), Err(broadcast::error::TryRecvError::Empty)));
        core.shutdown().await;
    }
}

async fn known_active() -> (tempfile::TempDir, Core, Arc<Registry>, Arc<Conn>, mpsc::Receiver<Out>) {
    let (temp, core) = fixture().await;
    let registry = core.host().test_registry();
    let scope = core.host().capture_start("fixture", "owner").await.unwrap();
    assert!(registry.set_start("fixture", "owner", AccountSpec::default(), &scope));
    let (conn, mut frames) = connection(&registry);
    let (id, reply) = conn.request(PendingKind::AccountStart("owner".into(), scope, false), "account.start",
        serde_json::json!({}), Duration::from_secs(1), None, &conn).unwrap();
    assert!(matches!(frames.try_recv(), Ok(Out::TrackedFrame(_,_))));
    resolve(&conn, &registry, RequestId::Number(id), Ok(serde_json::json!({})));
    reply.await.unwrap().unwrap();
    assert!(matches!(registry.removal_decision("fixture", "owner", Some(&conn.identity)), Decision::Dispatch));
    (temp, core, registry, conn, frames)
}

#[tokio::test]
async fn actual_external_frame_rejects_stale_catalog_and_original_native_run() {
    let (temp,core)=fixture().await;
    let registry=core.host().test_registry();
    registry.set_plugin_state("fixture",PluginState::Running {api_version:"1.2.0".into(),
        plugin_version:None,capabilities:Arc::new(Default::default())});
    let scope=core.host().capture_start("fixture","owner").await.unwrap();
    assert!(registry.set_start("fixture","owner",AccountSpec::default(),&scope));
    assert!(registry.update_start("fixture","owner",&scope,true,|record| {
        record.info.wanted=true;record.info.phase=AccountPhase::Starting;
    }).is_some());
    let (conn,mut frames)=connection(&registry);
    let (id,reply)=conn.request(PendingKind::AccountStart("owner".into(), scope, false),"account.start",
        serde_json::json!({}),Duration::from_secs(1),None,&conn).unwrap();
    assert!(matches!(frames.try_recv(),Ok(Out::TrackedFrame(_,_))));
    resolve(&conn,&registry,RequestId::Number(id),Ok(serde_json::json!({})));
    reply.await.unwrap().unwrap();
    let sources=core.managed_sources();
    let barriers=sources.owner_barriers();
    let mut sup=supervisor(&core,registry);
    sup.source_inputs=Some(barriers.clone());
    let observed=core.accounts().storage_binding_for("owner").await.unwrap().observation();
    let mut reservation=sources.reserve(observed,"pending-stage".into()).unwrap();
    let outside=temp.path().join("independent.bin");std::fs::write(&outside,b"outside").unwrap();
    let params=serde_json::json!({"account_id":"owner","path":outside});
    let run=core.host().running_account_token("fixture","owner").unwrap();
    let proof=barriers.prepare_generic(&sources.lookups(),"messages.send_file",&params).await.unwrap().unwrap();
    let input=super::super::inputs::InputScope::new(proof,run.clone());
    let frame=encode(&Request::new(23,"messages.send_file",&params)).unwrap();
    assert!(sup.queue_call(&conn,"messages.send_file",&params,frame.clone(),Some(&input)).unwrap());
    assert!(matches!(frames.try_recv(),Ok(Out::TrackedFrame(_,_))));
    let writer=core.stage_mutations().begin().unwrap();
    assert!(sup.queue_call(&conn,"messages.send_file",&params,frame.clone(),Some(&input)).is_err());
    assert!(matches!(frames.try_recv(),Err(mpsc::error::TryRecvError::Empty)));
    drop(writer);
    let proof=barriers.prepare_generic(&sources.lookups(),"messages.send_file",&params).await.unwrap().unwrap();
    let input=super::super::inputs::InputScope::new(proof,run);
    core.host().revoke_account_run("fixture","owner");
    assert!(sup.queue_call(&conn,"messages.send_file",&params,frame,Some(&input)).is_err());
    assert!(matches!(frames.try_recv(),Err(mpsc::error::TryRecvError::Empty)));
    reservation.no_new_source();drop(reservation);
    core.shutdown().await;
}

#[tokio::test]
async fn native_stop_queue_and_response_channel_loss_never_become_confirmation() {
    for lost_reply in [false, true] {
        let (_temp, core, registry, conn, frames) = known_active().await;
        let wait = super::super::removal::Wait::new();
        let (send, receive) = oneshot::channel();
        let mut frames = if lost_reply { Some(frames) } else { drop(frames); None };
        supervisor(&core, registry.clone()).handle_removal_stop(&conn, "owner".into(), wait.command(), send);
        if let Some(frames) = &mut frames {
            assert!(matches!(frames.try_recv(), Ok(Out::TrackedFrame(_,_))));
            // Lose the ACTUAL request sender, not just its native caller.
            let id = *conn.pending().keys().next().unwrap();
            drop(conn.pending().remove(&id));
        }
        assert_eq!(tokio::time::timeout(Duration::from_secs(5), receive).await.unwrap().unwrap(), RemovalStop::Refused);
        registry.update_account("fixture", "owner", |record| record.info.phase = AccountPhase::Stopped);
        assert!(matches!(registry.removal_decision("fixture", "owner", Some(&conn.identity)), Decision::Refuse));
        // A later positive attempt and healthy shutdown cannot erase this older unknown.
        let newer = core.host().capture_start("fixture", "owner").await.unwrap();
        assert!(registry.set_start("fixture", "owner", AccountSpec::default(), &newer));
        let (next, _frames) = connection(&registry);
        let (id, reply) = next.request(PendingKind::AccountStart("owner".into(), newer, false), "account.start",
            serde_json::json!({}), Duration::from_secs(1), None, &next).unwrap();
        resolve(&next, &registry, RequestId::Number(id), Ok(serde_json::json!({})));
        reply.await.unwrap().unwrap();
        registry.shutdown_confirmed("fixture", &next.identity);
        assert!(matches!(registry.removal_decision("fixture", "owner", Some(&next.identity)), Decision::Refuse));
        core.shutdown().await;
    }
}

#[tokio::test]
async fn dropped_or_timed_out_stop_waiter_preserves_queue_cancellation_and_actual_reply_observer() {
    for (dispatch, timed_out) in [(false, false), (false, true), (true, false), (true, true)] {
        let (_temp, core, registry, conn, mut frames) = known_active().await;
        let (commands, mut commands_rx) = mpsc::channel(1);
        registry.lock().get_mut("fixture").unwrap().cmd = Some(commands);
        let host = core.host().clone();
        let caller = tokio::spawn(async move { host.stop_for_removal("fixture", "owner").await });
        let command = tokio::time::timeout(Duration::from_secs(5), commands_rx.recv()).await.unwrap().unwrap();
        let Command::StopAccountForRemoval { account_id, queued, reply } = command else { panic!("expected native stop"); };
        let held_command = if dispatch {
            supervisor(&core, registry.clone()).handle_removal_stop(&conn, account_id, queued, reply);
            assert!(matches!(frames.try_recv(), Ok(Out::TrackedFrame(_,_))));
            assert!(matches!(registry.removal_decision("fixture", "owner", Some(&conn.identity)), Decision::Refuse));
            None
        } else { Some((account_id, queued, reply)) };
        if timed_out {
            assert_eq!(tokio::time::timeout(Duration::from_secs(5), caller).await.unwrap().unwrap(), RemovalStop::Refused);
        } else {
            caller.abort();
            assert!(tokio::time::timeout(Duration::from_secs(5), caller).await.unwrap().unwrap_err().is_cancelled());
        }
        if let Some((account, queued, reply)) = held_command {
            supervisor(&core, registry.clone()).handle_removal_stop(&conn, account, queued, reply);
            assert!(matches!(frames.try_recv(), Err(mpsc::error::TryRecvError::Empty)));
            assert!(matches!(registry.removal_decision("fixture", "owner", Some(&conn.identity)), Decision::Dispatch));
        } else {
            // The actual pending request survives both kinds of caller loss.
            // An exact late positive ACK settles only its own logical attempt.
            let id = *conn.pending().keys().next().unwrap();
            resolve(&conn, &registry, RequestId::Number(id), Ok(serde_json::json!({})));
            tokio::time::timeout(Duration::from_secs(5), async {
                while !matches!(registry.removal_decision("fixture", "owner", None), Decision::Local) {
                    tokio::task::yield_now().await;
                }
            }).await.unwrap();
            assert!(conn.pending().is_empty());
        }
        assert!(core.accounts().get("owner").await.unwrap().is_some()); // Stop alone never deletes.
        registry.lock().get_mut("fixture").unwrap().cmd = None;
        core.shutdown().await;
    }
}

#[tokio::test]
async fn original_status_and_queued_delivery_survive_stop_only_as_the_old_logical_origin() {
    use crate::host::{OwnedEventSink, OwnedStateChange};
    let (_temp, core) = fixture().await;
    let registry = core.host().test_registry();
    let scope = core.host().capture_start("fixture", "owner").await.unwrap();
    let original = scope.origin().unwrap().clone();
    assert!(registry.set_start("fixture", "owner", AccountSpec::default(), &scope));
    let (conn, mut frames) = owned_connection(&registry);
    let (id, response) = conn.request(PendingKind::AccountStart("owner".into(), scope, false), "account.start",
        serde_json::json!({}), Duration::from_secs(1), None, &conn).unwrap();
    assert!(matches!(frames.try_recv(), Ok(Out::TrackedFrame(_,_))));
    resolve(&conn, &registry, RequestId::Number(id), Ok(serde_json::json!({})));
    tokio::time::timeout(Duration::from_secs(5), response).await.unwrap().unwrap().unwrap();
    let mut changes = core.host().subscribe_owned();
    let (send, mut events) = mpsc::channel(1);
    let secrets: Arc<dyn SecretStore> = Arc::new(MemorySecretStore::new());
    handle_incoming(&conn, &registry, &secrets, &send, None, "status", Some(serde_json::json!({
        "account_id":"owner","state":"connected","detail":"old-detail","reconnecting":false,
        "me":{"id":"old-me","display_name":"Synthetic"}
    }))).await;
    let delivery = tokio::time::timeout(Duration::from_secs(5), events.recv()).await.unwrap().unwrap();
    assert!(delivery.origin.as_ref().unwrap().same(&original));
    let change = tokio::time::timeout(Duration::from_secs(5), changes.recv()).await.unwrap().unwrap();
    let OwnedStateChange::Account(snapshot) = change else { panic!("expected original account snapshot"); };
    assert!(snapshot.origin().same(&original));
    assert_eq!(snapshot.info().me.as_ref().unwrap().id, "old-me");
    assert_eq!(core.host().account_for_origin(&original).unwrap().info().detail.as_deref(), Some("old-detail"));
    // Frozen Empty permits extension object fields. The exact real Pending ID
    // still has to be resolved before the producer interval can be reused.
    let (stop, response) = conn.request(PendingKind::AccountStop("owner".into()), "account.stop",
        serde_json::json!({"account_id":"owner"}), Duration::from_secs(1), None, &conn).unwrap();
    assert!(conn.origins.as_ref().unwrap().freeze("owner").is_some());
    resolve(&conn, &registry, RequestId::Number(stop), Ok(serde_json::json!({"future":true})));
    tokio::time::timeout(Duration::from_secs(5), response).await.unwrap().unwrap().unwrap();
    assert!(conn.origins.as_ref().unwrap().freeze("owner").is_none());
    let created = core.accounts().get("owner").await.unwrap().unwrap().created_at;
    core.accounts().remove("owner").await.unwrap();
    core.open_db().unwrap().conn().execute_batch(&format!("CREATE TRIGGER equal_birth_owner AFTER INSERT ON account
        WHEN NEW.account_id='owner' BEGIN UPDATE account SET created_at={created} WHERE account_id=NEW.account_id; END;")).unwrap();
    core.accounts().add(NewAccount::new("fixture").id("owner").no_start()).await.unwrap();
    core.open_db().unwrap().conn().execute_batch("DROP TRIGGER equal_birth_owner").unwrap();
    assert!(original.is_revoked());
    assert!(core.host().accounts_owned().is_empty());
    assert!(core.host().accounts().is_empty());
    assert!(core.host().plugin("fixture").unwrap().accounts.is_empty());
    assert!(core.host().plugins().iter().all(|plugin| plugin.accounts.is_empty()));
    assert!(core.host().account("fixture", "owner").is_none());
    assert!(core.host().account_for_origin(&original).is_none());
    let new_scope = core.host().capture_start("fixture", "owner").await.unwrap();
    let new_origin = new_scope.origin().unwrap().clone();
    assert!(!new_origin.same(&original));
    assert!(registry.set_start("fixture", "owner", AccountSpec::default(), &new_scope));
    let (start, response) = conn.request(PendingKind::AccountStart("owner".into(), new_scope, false), "account.start",
        serde_json::json!({}), Duration::from_secs(1), None, &conn).unwrap();
    resolve(&conn, &registry, RequestId::Number(start), Ok(serde_json::json!({})));
    tokio::time::timeout(Duration::from_secs(5), response).await.unwrap().unwrap().unwrap();
    assert!(conn.origins.as_ref().unwrap().freeze("owner").unwrap().same(&new_origin));
    assert!(delivery.origin.as_ref().unwrap().same(&original)); // Never relabel at dequeue.
    core.ingest().deliver_owned("fixture", delivery.origin.unwrap(), delivery.event).await.unwrap();
    let current = core.accounts().get("owner").await.unwrap().unwrap();
    assert!(current.me_user_id.is_none()); assert!(current.state_detail.is_none());
    let handles: i64 = core.open_db().unwrap().conn().query_row("SELECT COUNT(*) FROM platform_handle WHERE account_id='owner'", [], |row| row.get(0)).unwrap();
    assert_eq!(handles, 0);
    assert!(core.host().account_for_origin(&new_origin).unwrap().info().me.is_none());
    assert!(snapshot.origin().is_revoked());
    core.shutdown().await;
}

#[tokio::test]
async fn unknown_account_native_stop_ends_the_same_connection_origin_interval() {
    let (_temp, core) = fixture().await;
    let registry = core.host().test_registry();
    let scope = core.host().capture_start("fixture", "owner").await.unwrap();
    assert!(registry.set_start("fixture", "owner", AccountSpec::default(), &scope));
    let (conn, _frames) = owned_connection(&registry);
    let (start, response) = conn.request(PendingKind::AccountStart("owner".into(), scope.clone(), false), "account.start",
        serde_json::json!({}), Duration::from_secs(1), None, &conn).unwrap();
    resolve(&conn, &registry, RequestId::Number(start), Ok(serde_json::json!({})));
    tokio::time::timeout(Duration::from_secs(5), response).await.unwrap().unwrap().unwrap();
    let (stop, response) = conn.request(PendingKind::AccountStop("owner".into()), "account.stop",
        serde_json::json!({"account_id":"owner"}), Duration::from_secs(1), None, &conn).unwrap();
    resolve(&conn, &registry, RequestId::Number(stop), Err(ErrorObject::new(ErrorCode::UnknownAccount, "already stopped")));
    assert!(tokio::time::timeout(Duration::from_secs(5), response).await.unwrap().unwrap().is_err());
    assert!(conn.origins.as_ref().unwrap().freeze("owner").is_none());
    let next = scope.replay();
    assert!(registry.set_start("fixture", "owner", AccountSpec::default(), &next));
    let (start, response) = conn.request(PendingKind::AccountStart("owner".into(), next, false), "account.start",
        serde_json::json!({}), Duration::from_secs(1), None, &conn).unwrap();
    resolve(&conn, &registry, RequestId::Number(start), Ok(serde_json::json!({})));
    tokio::time::timeout(Duration::from_secs(5), response).await.unwrap().unwrap().unwrap();
    core.shutdown().await;
}

#[tokio::test]
async fn native_origin_interval_is_not_retagged_by_unknown_or_wrong_stop_completion() {
    let (_temp, core) = fixture().await;
    let (_other_temp, other) = fixture().await;
    let scope = core.host().capture_start("fixture", "owner").await.unwrap();
    let old = scope.origin().unwrap().clone();
    let foreign_scope = other.host().capture_start("fixture", "owner").await.unwrap();
    let foreign = foreign_scope.origin().unwrap().clone();
    let origins = super::super::origins::Origins::new();
    origins.start("owner", &old).unwrap().commit();
    assert!(origins.start("owner", &foreign).is_none());
    let identity = Arc::new(()); let stopping = LifecycleRequest::new(&identity, 1);
    origins.stop("owner", stopping).unwrap().commit();
    origins.stop_confirmed("owner", &LifecycleRequest::new(&Arc::new(()), 1));
    assert!(origins.freeze("owner").unwrap().same(&old));
    assert!(origins.start("owner", &foreign).is_none());
    origins.stop_confirmed("owner", &LifecycleRequest::new(&identity, 2));
    assert!(origins.freeze("owner").unwrap().same(&old));
    // No failed/unknown/native-local phase path ends this interval. Only resolve
    // of the exact stop above can do that, exercised by the actual Pending test.
    core.shutdown().await; other.shutdown().await;
}

#[tokio::test]
async fn bound_status_without_this_connections_start_origin_cannot_adopt_another_peers_record() {
    let (_temp, core) = fixture().await;
    let registry = core.host().test_registry();
    let scope = core.host().capture_start("fixture", "owner").await.unwrap();
    assert!(registry.set_start("fixture", "owner", AccountSpec::default(), &scope));
    let (started, _frames) = owned_connection(&registry);
    let (id, response) = started.request(PendingKind::AccountStart("owner".into(), scope, false), "account.start",
        serde_json::json!({}), Duration::from_secs(1), None, &started).unwrap();
    resolve(&started, &registry, RequestId::Number(id), Ok(serde_json::json!({})));
    tokio::time::timeout(Duration::from_secs(5), response).await.unwrap().unwrap().unwrap();
    let before = core.host().account("fixture", "owner").unwrap();
    let (foreign, _foreign_frames) = owned_connection(&registry);
    let mut changes = core.host().subscribe_owned();
    let (send, mut deliveries) = mpsc::channel(1);
    let secrets: Arc<dyn SecretStore> = Arc::new(MemorySecretStore::new());
    handle_incoming(&foreign, &registry, &secrets, &send, None, "status", Some(serde_json::json!({
        "account_id":"owner","state":"connected","detail":"foreign-context","reconnecting":false,
        "me":{"id":"foreign-me","display_name":"Synthetic"}
    }))).await;
    assert_eq!(core.host().account("fixture", "owner").unwrap(), before);
    assert!(matches!(changes.try_recv(), Err(broadcast::error::TryRecvError::Empty)));
    assert!(matches!(deliveries.try_recv(), Err(mpsc::error::TryRecvError::Empty)));
    core.shutdown().await;
}

#[tokio::test]
async fn same_owner_actual_restart_and_replay_require_fresh_native_self_identity() {
    for replay in [false,true] {
        let (_temp,core)=fixture().await;let registry=core.host().test_registry();
        registry.set_plugin_state("fixture",PluginState::Running {api_version:"1.2.0".into(),
            plugin_version:None,capabilities:Arc::new(ch_protocol::capabilities::Capabilities::default())});
        let scope=core.host().capture_start("fixture","owner").await.unwrap();
        let (conn,mut frames)=owned_connection(&registry);let sup=supervisor(&core,registry.clone());
        let (send,receive)=oneshot::channel();
        sup.begin_account_start(&conn,"owner",AccountSpec::default(),scope.clone(),Some(send)).await;
        assert!(matches!(frames.try_recv(),Ok(Out::TrackedFrame(_,_))));
        let id=*conn.pending().keys().next().unwrap();
        resolve(&conn,&registry,RequestId::Number(id),Ok(serde_json::json!({})));
        tokio::time::timeout(Duration::from_secs(5),receive).await.unwrap().unwrap().unwrap();
        let (send,mut events)=mpsc::channel(1);let secrets:Arc<dyn SecretStore>=Arc::new(MemorySecretStore::new());
        handle_incoming(&conn,&registry,&secrets,&send,None,"status",Some(serde_json::json!({
            "account_id":"owner","state":"connected","me":{"id":"old-self","display_name":"Synthetic old self"}
        }))).await;
        drop(tokio::time::timeout(Duration::from_secs(5),events.recv()).await.unwrap().unwrap());
        assert_eq!(core.host().account("fixture","owner").unwrap().me.unwrap().id,"old-self");
        let old_run=core.host().running_account_token("fixture","owner").unwrap();
        let (stop,response)=conn.request(PendingKind::AccountStop("owner".into()),"account.stop",
            serde_json::json!({"account_id":"owner"}),Duration::from_secs(1),None,&conn).unwrap();
        assert!(matches!(frames.try_recv(),Ok(Out::TrackedFrame(_,_))));
        resolve(&conn,&registry,RequestId::Number(stop),Ok(serde_json::json!({})));
        tokio::time::timeout(Duration::from_secs(5),response).await.unwrap().unwrap().unwrap();
        assert!(old_run.is_cancelled());
        // Historical identity can remain for a stopped display. It cannot become
        // a new running identity merely because the logical owner is unchanged.
        let next=if replay {registry.account_start("fixture","owner").unwrap().1} else {scope.replay()};
        assert!(scope.same_owner(&next));assert!(!scope.same(&next));
        let (reply,done)=oneshot::channel();
        sup.begin_account_start(&conn,"owner",AccountSpec::default(),next.clone(),Some(reply)).await;
        assert!(matches!(frames.try_recv(),Ok(Out::TrackedFrame(_,_))));
        assert_eq!(core.host().account("fixture","owner").unwrap().phase,AccountPhase::Starting);
        assert!(core.host().account("fixture","owner").unwrap().me.is_none(),"clear before exposing the new start frame");
        let id=*conn.pending().keys().next().unwrap();
        resolve(&conn,&registry,RequestId::Number(id),Ok(serde_json::json!({})));
        tokio::time::timeout(Duration::from_secs(5),done).await.unwrap().unwrap().unwrap();
        assert!(!core.host().running_account_token("fixture","owner").unwrap().is_cancelled());
        assert!(core.host().account("fixture","owner").unwrap().me.is_none(),"new run cannot borrow old self identity");
        handle_incoming(&conn,&registry,&secrets,&send,None,"status",Some(serde_json::json!({"account_id":"owner","state":"connected"}))).await;
        drop(tokio::time::timeout(Duration::from_secs(5),events.recv()).await.unwrap().unwrap());
        assert!(core.host().account("fixture","owner").unwrap().me.is_none(),"status without me is not authenticated identity");
        handle_incoming(&conn,&registry,&secrets,&send,None,"status",Some(serde_json::json!({
            "account_id":"owner","state":"connected","me":{"id":"fresh-self","display_name":"Synthetic new self"}
        }))).await;
        drop(tokio::time::timeout(Duration::from_secs(5),events.recv()).await.unwrap().unwrap());
        assert_eq!(core.host().account("fixture","owner").unwrap().me.unwrap().id,"fresh-self");
        let (send,receive)=oneshot::channel();
        sup.handle_start(&conn,"owner".into(),AccountSpec::default(),next.replay(),send).await;
        assert!(matches!(receive.await.unwrap(),Err(HostError::AccountAlreadyStarted(_))));
        assert!(frames.try_recv().is_err());
        assert_eq!(core.host().account("fixture","owner").unwrap().me.unwrap().id,"fresh-self","rejected duplicate start keeps current identity");
        // No native child/process is installed in this isolated Pending fixture.
        conn.fail_all(&registry,"synthetic test ended");core.shutdown().await;
    }
}

#[tokio::test]
async fn read_receipt_ghost_toggle_vetoes_a_queued_actual_writer_before_first_byte() {
    use crate::{history::ChatKey, runtime::MarkReadError};
    use std::{future::Future, pin::Pin, task::{Context, Poll}};

    struct HeldWrite {
        entered: Option<oneshot::Sender<()>>,
        release: oneshot::Receiver<()>,
    }

    impl tokio::io::AsyncWrite for HeldWrite {
        fn poll_write(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            _: &[u8],
        ) -> Poll<std::io::Result<usize>> {
            assert!(Pin::new(&mut self.release).poll(cx).is_pending(), "late ghost must veto before polling stdin again");
            self.entered.take().unwrap().send(()).unwrap();
            Poll::Pending
        }

        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Poll::Ready(Ok(()))
        }

        fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    let (_temp, core) = fixture().await;
    core.drain_initial_references_for_test().await;
    let registry = core.host().test_registry();
    let mut capabilities = ch_protocol::Capabilities::new();
    capabilities.enable("read_receipts");
    registry.set_plugin_state("fixture", PluginState::Running {
        api_version: "1.2.0".into(), plugin_version: None, capabilities: Arc::new(capabilities),
    });
    let started = core.host().capture_start("fixture", "owner").await.unwrap();
    assert!(registry.set_start("fixture", "owner", AccountSpec::default(), &started));
    registry.update_start("fixture", "owner", &started, true, |record| {
        record.info.wanted = true;
        record.info.phase = AccountPhase::Running;
        record.info.state = AccountState::Connected;
    });
    let (generation, row) = core.ingest().with_ingest(|ingest| {
        let conn = ingest.db().conn();
        let id = ch_db::insert_conversation(conn, &ch_db::ConversationRow {
            account_id: "owner".into(), chat_id: "chat".into(), kind: "group".into(),
            unread_count: 2, ..Default::default()
        }).unwrap();
        let row_id = ch_db::insert_message(conn, &ch_db::MessageRow {
            conversation_id: id, message_id: "10".into(), direction: "in".into(),
            ..Default::default()
        }).unwrap();
        let row = ch_db::get_message(conn, id, "10").unwrap().unwrap();
        assert_eq!(row.id, row_id);
        (ch_db::history_generation(conn, id).unwrap(), row)
    }).await.unwrap();
    let owner = core.accounts().storage_observation_for("owner").await.unwrap();
    let proof = core.observe_conversation_read(owner, ChatKey::new("owner", "chat"), generation, &row).await.unwrap();
    let receipt = core.original_read_frame(proof).await.unwrap();
    assert_eq!(receipt.accept_result(true), Err(MarkReadError::Conflict));
    let params = serde_json::to_value(receipt.params()).unwrap();
    let lease = Arc::new(core.ingest().shared_ingest().lock().unwrap().ordinary_send_fence()
        .send("owner", "chat").unwrap());
    let (conn, queued) = connection(&registry);
    let id = 19;
    let method = "read.send_receipt";
    let timeout = Duration::from_secs(8);
    let expires = Instant::now() + timeout;
    let (reply, result) = oneshot::channel();
    let record = ordinary_send::Record::new(conn.clone(), id, method, &params, expires, None,
        ordinary_send::Owners {lease, sign_out_work: None, album: None, receipt: Some((receipt.clone(), registry.clone())), forward: None, scheduled: None, attention: None});
    conn.ordinary_sends().insert(id, record.clone());
    conn.pending().insert(id, Pending {owner: PendingOwner::default(), kind: PendingKind::OrdinarySend(record.clone()),
        method, deadline: expires, timeout, reply, _done: None});
    assert!(record.queue(encode(&Request::new(id, method, &params)).unwrap()));
    let (entered, first_poll) = oneshot::channel();
    let (release, blocked) = oneshot::channel();
    let writer = tokio::spawn(writer_loop(HeldWrite {entered: Some(entered), release: blocked}, queued));
    tokio::time::timeout(timeout, first_poll).await.unwrap().unwrap();
    core.host().set_ghost_mode(true).await;
    conn.writer.try_send(Out::Close).unwrap_or_else(|_| panic!("fixture writer closed"));
    release.send(()).unwrap();
    assert!(tokio::time::timeout(timeout, writer).await.unwrap().unwrap().is_none());
    assert_eq!(result.await.unwrap().unwrap_err().code(), ErrorCode::Cancelled);
    assert_eq!(receipt.accept_result(true), Err(MarkReadError::Conflict));
    assert!(!conn.ordinary_sends().contains_key(&id));
    drop(record);
    drop(receipt);
    core.shutdown().await;
}

#[tokio::test]
async fn original_recording_responses_and_cancellation_require_actual_byte_zero() {
    use crate::managed_stage::RecordingKind;
    use std::{future::Future, pin::Pin, task::{Context, Poll}};

    struct HeldVoiceWrite {
        entered: Option<oneshot::Sender<()>>,
        release: Option<oneshot::Receiver<()>>,
        flushed: Option<oneshot::Sender<()>>,
        frames: Arc<Mutex<Vec<Vec<u8>>>>,
    }
    impl tokio::io::AsyncWrite for HeldVoiceWrite {
        fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, bytes: &[u8])
            -> Poll<std::io::Result<usize>> {
            if self.release.as_mut().is_some_and(|release| Pin::new(release).poll(cx).is_pending()) {
                if let Some(entered) = self.entered.take() { let _ = entered.send(()); }
                return Poll::Pending;
            }
            self.release = None;
            self.frames.lock().unwrap().push(bytes.to_vec());
            Poll::Ready(Ok(bytes.len()))
        }
        fn poll_flush(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            if let Some(flushed) = self.flushed.take() { let _ = flushed.send(()); }
            Poll::Ready(Ok(()))
        }
        fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    async fn reader_checkpoint(conn: &Conn, peer: &mut tokio::io::DuplexStream, deadline: Instant) {
        let (reply, observed) = oneshot::channel();
        conn.pending().insert(62, Pending {
            owner: PendingOwner::default(), kind: PendingKind::Call, method: "ping",
            deadline, timeout: Duration::from_secs(8), reply, _done: None,
        });
        peer.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":62,\"result\":{}}\n").await.unwrap();
        tokio::time::timeout(Duration::from_secs(5), observed).await.unwrap().unwrap().unwrap();
    }

    let (_temp, core) = fixture().await;
    let registry = core.host().test_registry();
    let scope = core.host().capture_start("fixture", "owner").await.unwrap();
    let mut caps = ch_protocol::Capabilities::new();
    caps.enable("send.voice");
    caps.enable("send.video_note");
    let malformed = b"{\"jsonrpc\":\"2.0\",\"id\":61,\"result\":{},\"res\\u0075lt\":{}}\n";
    for (kind, mode) in [
        (RecordingKind::Voice, "final"), (RecordingKind::Voice, "collision"),
        (RecordingKind::Voice, "timeout"), (RecordingKind::Voice, "cancel"),
        (RecordingKind::VideoNote, "final"), (RecordingKind::VideoNote, "collision"),
        (RecordingKind::VideoNote, "cancel"),
    ] {
        let success = encode(&Response::ok(RequestId::Number(61), serde_json::json!({
            "message":{"id":"actual","chat_id":"chat","direction":"out",
                "sent_at":"2026-01-01T00:00:00.000Z","media":{"kind":kind.file_kind()}},
        }))).unwrap();
        let (mut conn, queued) = connection(&registry);
        Arc::get_mut(&mut conn).unwrap().producer =
            super::super::managed::Instance::spawned(Some(std::process::id()));
        let producer = super::super::NativeProducer::capture(
            &conn.producer, scope.origin().unwrap().clone(), CancellationToken::new(), &caps,
        ).unwrap();
        let completion = crate::outbox::ManagedCompletion::for_recording_transport_test(&core, producer.clone(), kind);
        let id = 61;
        let cancel = CancellationToken::new();
        let gate = Arc::new(ManagedPublication {
            kind: Some(kind), scheduled: None,
            id, producer, cancel: cancel.clone(), connection: Arc::downgrade(&conn),
            publication: Mutex::new(()), published: AtomicBool::new(false),
        });
        let (reply, mut response) = oneshot::channel();
        let (done, done_rx) = oneshot::channel();
        let deadline = Instant::now() + Duration::from_secs(8);
        conn.pending().insert(id, Pending {
            owner: PendingOwner { managed: Some(gate.clone()), ..Default::default() },
            kind: PendingKind::ManagedFile(Box::new(completion)),
            method: "messages.send_file", deadline, timeout: Duration::from_secs(8), reply, _done: Some(done),
        });
        let watcher = tokio::spawn(conn.clone().watch_managed_cancel(id, cancel.clone(), done_rx, Some(gate.clone())));
        let (entered, at_first_poll) = oneshot::channel();
        let (release, wait) = oneshot::channel();
        let (flushed, after_flush) = oneshot::channel();
        let frame = encode(&Request::new(id, "messages.send_file", serde_json::json!({
            "account_id":"owner","kind":kind.file_kind(),
        }))).unwrap();
        assert!(conn.send_owned_frame(frame.clone(), gate.clone(), gate.clone()));
        let frames = Arc::new(Mutex::new(Vec::new()));
        let writer = tokio::spawn(writer_loop(HeldVoiceWrite {
            entered: Some(entered), release: Some(wait), flushed: Some(flushed), frames: frames.clone(),
        }, queued));
        tokio::time::timeout(Duration::from_secs(5), at_first_poll).await.unwrap().unwrap();
        let (mut peer, input) = tokio::io::duplex(8192);
        let (deliver, _events) = mpsc::channel(1);
        let reader = tokio::spawn(reader_loop(conn.clone(), input, registry.clone(),
            Arc::new(MemorySecretStore::new()), deliver));

        peer.write_all(malformed).await.unwrap();
        peer.write_all(&success).await.unwrap();
        reader_checkpoint(&conn, &mut peer, deadline).await;
        assert!(!gate.published.load(Ordering::Acquire), "{mode}");
        assert!(matches!(response.try_recv(), Err(oneshot::error::TryRecvError::Empty)), "{mode}");
        assert!(conn.pending().contains_key(&id) && !conn.late().contains_key(&id), "{mode}");

        if mode == "timeout" {
            conn.expire_guarded_managed(deadline);
            peer.write_all(&success).await.unwrap();
            reader_checkpoint(&conn, &mut peer, deadline).await;
        } else if mode == "cancel" {
            cancel.cancel();
            tokio::time::timeout(Duration::from_secs(5), watcher).await.unwrap().unwrap();
            assert!(conn.pending().contains_key(&id));
        }

        release.send(()).unwrap();
        let unpublished = matches!(mode, "timeout" | "cancel");
        if unpublished {
            // Queue an independent marker so a flush proves the real writer
            // drained the original refused frame and any unwanted cancel.
            assert!(conn.send_frame(b"{}\n".to_vec()));
        }
        tokio::time::timeout(Duration::from_secs(5), after_flush).await.unwrap().unwrap();
        if mode == "collision" {
            peer.write_all(malformed).await.unwrap();
            reader_checkpoint(&conn, &mut peer, deadline).await;
            assert!(response.try_recv().unwrap().is_err());
            assert!(conn.late().get(&id).and_then(|late| late.managed.as_ref())
                .is_some_and(|original| Arc::ptr_eq(original, &gate)));
            peer.write_all(&success).await.unwrap();
            reader_checkpoint(&conn, &mut peer, deadline).await;
            assert!(!conn.late().contains_key(&id));
        } else if unpublished {
            assert!(response.await.unwrap().is_err());
            assert!(!conn.late().contains_key(&id));
            assert_eq!(frames.lock().unwrap().as_slice(), &[b"{}\n".to_vec()]);
        } else {
            peer.write_all(&success).await.unwrap();
            let reply = tokio::time::timeout(Duration::from_secs(5), response).await.unwrap().unwrap().unwrap();
            assert_eq!(reply["message"]["id"], "actual");
            assert_eq!(frames.lock().unwrap().as_slice(), &[frame]);
        }
        drop(peer);
        reader.await.unwrap().unwrap();
        assert_eq!(gate.published.load(Ordering::Acquire), !unpublished);
        writer.abort();
        let _ = writer.await;
    }
    core.shutdown().await;
}

#[tokio::test]
async fn poll_ack_can_arrive_before_the_first_positive_write_returns() {
    use std::{pin::Pin, sync::mpsc as sync_mpsc, task::{Context, Poll}};

    struct HeldPollWrite {
        accepted: Option<oneshot::Sender<Vec<u8>>>,
        release: sync_mpsc::Receiver<()>,
    }
    impl tokio::io::AsyncWrite for HeldPollWrite {
        fn poll_write(mut self: Pin<&mut Self>, _: &mut Context<'_>, bytes: &[u8])
            -> Poll<std::io::Result<usize>> {
            self.accepted.take().unwrap().send(bytes.to_vec()).unwrap();
            self.release.recv_timeout(Duration::from_secs(5)).unwrap();
            Poll::Ready(Ok(bytes.len()))
        }
        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Poll::Ready(Ok(()))
        }
        fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    let (_temp, core) = fixture().await;
    let registry = core.host().test_registry();
    let (conn, queued) = connection(&registry);
    let id = NEXT_REQUEST_ID.fetch_add(1, Ordering::Relaxed);
    let method = "polls.create";
    let timeout = Duration::from_secs(8);
    let deadline = Instant::now() + timeout;
    let params = serde_json::json!({"account_id":"owner","chat_id":"chat","question":"Fixture?","options":["One","Two"]});
    let lease = Arc::new(crate::clear_history::SendFence::default().send("owner", "chat").unwrap());
    let record = ordinary_send::Record::new(conn.clone(), id, method, &params, deadline, None,
        ordinary_send::Owners { lease, sign_out_work: None, album: None, receipt: None,
            forward: None, scheduled: None, attention: None });
    let (reply, mut received) = oneshot::channel();
    conn.ordinary_sends().insert(id, record.clone());
    conn.pending().insert(id, Pending { owner: PendingOwner::default(),
        kind: PendingKind::OrdinarySend(record.clone()), method, deadline, timeout, reply, _done: None });
    let frame = encode(&Request::new(id, method, &params)).unwrap();
    assert!(record.queue(frame.clone()));
    assert!(conn.writer.try_send(Out::Close).is_ok());

    let (accepted, recorded) = oneshot::channel();
    let (release, wait) = sync_mpsc::channel();
    let runtime = tokio::runtime::Handle::current();
    let writer = tokio::task::spawn_blocking(move || {
        runtime.block_on(writer_loop(HeldPollWrite { accepted: Some(accepted), release: wait }, queued))
    });
    assert_eq!(tokio::time::timeout(timeout, recorded).await.unwrap().unwrap(), frame);
    let gate = record.publication_gate().expect("ordinary polls need the publication gate");
    assert!(matches!(gate.try_lock(), Err(std::sync::TryLockError::WouldBlock)));

    let acknowledgement = serde_json::json!({"message":{"id":"created-poll","chat_id":"chat","direction":"out",
        "sent_at":"2026-11-01T00:00:00.000Z","poll":{"id":"fixture-poll","question":"Fixture?","options":[
            {"id":"1","text":"One"},{"id":"2","text":"Two"}]}}});
    let response = encode(&Response::ok(RequestId::Number(id), acknowledgement.clone())).unwrap();
    let (arrived, arriving) = oneshot::channel();
    let reader_conn = conn.clone();
    let reader = tokio::task::spawn_blocking(move || {
        arrived.send(()).unwrap();
        assert!(!ordinary_send::observe_response(&reader_conn, &response));
        resolve(&reader_conn, &registry, RequestId::Number(id), Ok(acknowledgement.clone()));
        acknowledgement
    });
    tokio::time::timeout(timeout, arriving).await.unwrap().unwrap();
    assert!(matches!(received.try_recv(), Err(oneshot::error::TryRecvError::Empty)));
    release.send(()).unwrap();
    let expected = tokio::time::timeout(timeout, reader).await.unwrap().unwrap();
    assert_eq!(tokio::time::timeout(timeout, received).await.unwrap().unwrap().unwrap(), expected);
    assert!(tokio::time::timeout(timeout, writer).await.unwrap().unwrap().is_none());
    assert!(!conn.ordinary_sends().contains_key(&id));
    core.shutdown().await;
}

#[tokio::test]
async fn scheduled_response_decoded_before_pending_birth_cannot_steal_original_writer() {
    use serde_json::json;
    let (_temp, core) = fixture().await;
    let registry = core.host().test_registry();
    let (mut conn, frames) = connection(&registry);
    let account = core.accounts().storage_observation_for("owner").await.unwrap();
    let scope = core.host().capture_start("fixture", "owner").await.unwrap();
    Arc::get_mut(&mut conn).unwrap().producer = super::super::managed::Instance::spawned(Some(1));
    let capabilities = serde_json::from_value(json!({"send.schedule":true})).unwrap();
    let connected = CancellationToken::new();
    let producer = super::super::NativeProducer::capture(
        &conn.producer, scope.origin().unwrap().clone(), connected.clone(), &capabilities,
    ).unwrap();
    let at = ch_protocol::common::Timestamp::from_unix_millis(
        ch_db::now_millis() / 1000 * 1000 + 300_000,
    ).unwrap();
    let (row, conversation) = {
        let db = core.open_db().unwrap();
        ch_db::insert_conversation(db.conn(), &ch_db::ConversationRow {
            account_id: "owner".into(), chat_id: "chat".into(), kind: "group".into(),
            created_at: 1, ..Default::default()
        }).unwrap();
        let row_id = ch_db::insert_outbox(db.conn(), &ch_db::OutboxRow {
            account_id: "owner".into(), chat_id: "chat".into(), client_id: "scheduling-race".into(),
            kind: "send_text".into(), method: "messages.send".into(),
            params: json!({"account_id":"owner","chat_id":"chat","client_id":"scheduling-race",
                "text":"original https://example.test","schedule_at":at}),
            created_at: 1, ..Default::default()
        }).unwrap();
        db.conn().execute("UPDATE outbox SET state='sending' WHERE id=?1", [row_id]).unwrap();
        (ch_db::get_outbox(db.conn(), row_id).unwrap().unwrap(),
            ch_db::get_conversation(db.conn(), "owner", "chat").unwrap().unwrap())
    };
    let scheduled = crate::outbox::ScheduledTextFrame::for_host_test(
        core.ingest().shared_ingest(), account, producer, connected, conversation, row,
    );
    let id = NEXT_REQUEST_ID.fetch_add(1, Ordering::Relaxed);
    let reply = |message_id: &str| json!({"message":{"id":message_id,"direction":"out","chat_id":"chat",
        "text":"original https://example.test","is_scheduled":true,"sent_at":at,
        "link_preview":{"url":"https://example.test","media":{"kind":"photo"}}}});
    let premature = format!("{}\n", json!({"jsonrpc":"2.0","id":id,"result":reply("premature")}));
    let mut decoder = FrameReader::new(premature.as_bytes());
    let decoded = decoder.next_checked(|bytes| {
        assert!(!ordinary_send::observe_response(&conn, bytes), "the original reader saw no record yet");
        None
    }).await.unwrap().unwrap();
    let Frame::Envelope(Envelope::Success(decoded)) = decoded else { panic!("premature result was decodable"); };

    // Install and queue the actual ordinary writer only after the raw snapshot.
    let deadline = Instant::now() + Duration::from_secs(8);
    let lease = Arc::new(crate::clear_history::SendFence::default().send("owner", "chat").unwrap());
    let record = ordinary_send::Record::new(conn.clone(), id, "messages.send", scheduled.wire(),
        deadline, None, ordinary_send::Owners { lease, sign_out_work: None, album: None,
            receipt: None, forward: None, scheduled: Some(scheduled.clone()), attention: None });
    let (send, mut received) = oneshot::channel();
    conn.ordinary_sends().insert(id, record.clone());
    conn.pending().insert(id, Pending { owner: PendingOwner::default(),
        kind: PendingKind::OrdinarySend(record.clone()), method: "messages.send",
        deadline, timeout: Duration::from_secs(8), reply: send, _done: None });
    assert!(record.queue(encode(&Request::new(id, "messages.send", scheduled.wire())).unwrap()));

    resolve(&conn, &registry, decoded.id.clone(), Ok(decoded.result.clone()));
    assert!(matches!(received.try_recv(), Err(oneshot::error::TryRecvError::Empty)));
    assert!(conn.pending().contains_key(&id) && !scheduled.published());

    let (delivery, _) = mpsc::channel(1);
    let secrets: Arc<dyn SecretStore> = Arc::new(MemorySecretStore::new());
    let malformed = format!(r#"{{"jsonrpc":"2.0","id":{id},"id":{id},"result":{{}}}}"#) + "\n";
    reader_loop(conn.clone(), malformed.as_bytes(), registry.clone(), secrets.clone(), delivery.clone())
        .await.unwrap();
    assert!(matches!(received.try_recv(), Err(oneshot::error::TryRecvError::Empty)));
    assert!(conn.pending().contains_key(&id) && !scheduled.published());

    let (output, input) = tokio::io::duplex(8192);
    let writer = tokio::spawn(writer_loop(output, frames));
    let mut native = FrameReader::new(input);
    let command = tokio::time::timeout(Duration::from_secs(5), native.next()).await.unwrap().unwrap().unwrap();
    assert!(matches!(command, Frame::Envelope(Envelope::Request(command))
        if command.id == RequestId::Number(id) && command.method == "messages.send"));
    // The old decoded snapshot stays unauthorized even after real publication.
    resolve(&conn, &registry, decoded.id, Ok(decoded.result));
    assert!(matches!(received.try_recv(), Err(oneshot::error::TryRecvError::Empty)));

    let positive = format!("{}\n", json!({"jsonrpc":"2.0","id":id,"result":reply("genuine")}));
    reader_loop(conn.clone(), positive.as_bytes(), registry.clone(), secrets, delivery).await.unwrap();
    assert!(scheduled.published());
    assert_eq!(received.try_recv().expect("raw observer settled original").unwrap(), reply("genuine"));
    assert!(!conn.pending().contains_key(&id));
    assert!(!conn.ordinary_sends().contains_key(&id));
    writer.abort();
    let _ = writer.await;
    core.shutdown().await;
}

#[tokio::test]
async fn service_pin_settlement_releases_read_bookkeeping_but_retains_actual_flush_owner() {
    use crate::{clear_history::SendFence, runtime::forward_publication::ForwardPublication};
    use serde_json::json;
    use std::{future::Future, pin::Pin, task::{Context, Poll}};

    struct HeldFlush {
        entered: Option<oneshot::Sender<()>>,
        resume: Option<oneshot::Receiver<()>>,
    }
    impl tokio::io::AsyncWrite for HeldFlush {
        fn poll_write(self: Pin<&mut Self>, _: &mut Context<'_>, bytes: &[u8]) -> Poll<std::io::Result<usize>> {
            Poll::Ready(Ok(bytes.len()))
        }
        fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            if let Some(entered) = self.entered.take() { let _ = entered.send(()); }
            if self.resume.as_mut().is_some_and(|resume| Pin::new(resume).poll(cx).is_pending()) {
                return Poll::Pending;
            }
            self.resume = None;
            Poll::Ready(Ok(()))
        }
        fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    let (_temp, core) = fixture().await;
    let registry = core.host().test_registry();
    // Exercise the real SQLite publication gate without unrelated Core
    // maintenance competing for its intentional first-write try_lock.
    let ingest = Arc::new(Mutex::new(crate::ingest::Ingest::new(
        ch_db::Db::open_in_memory().unwrap(), crate::ingest::IngestOptions::default(),
    )));
    for mode in ["not-found", "wrong-target", "deadline", "positive"] {
        let (conn, queued) = connection(&registry);
        let fence = SendFence::default();
        let id = NEXT_REQUEST_ID.fetch_add(1, Ordering::Relaxed);
        let method = "messages.get";
        let timeout = Duration::from_secs(8);
        let deadline = Instant::now() + timeout;
        let at = ch_protocol::Timestamp::from_unix_millis(20_000).unwrap();
        let params = json!({"account_id":"owner","chat_id":"-42","message_id":"10"});
        let record = ordinary_send::Record::new(conn.clone(), id, method, &params, deadline, None,
            ordinary_send::Owners {
                lease: Arc::new(fence.send("owner", "-42").unwrap()),
                sign_out_work: Some(registry.sign_out_lanes.admit("fixture", "owner").unwrap()),
                album: None, receipt: None,
                forward: Some(ForwardPublication::service_pin_for_host_test(ingest.clone(),"-42","10",at)),
                scheduled: None, attention: None,
            });
        let (send, mut received) = oneshot::channel();
        conn.ordinary_sends().insert(id,record.clone());
        conn.pending().insert(id,Pending {owner:PendingOwner::default(),kind:PendingKind::OrdinarySend(record.clone()),
            method,deadline,timeout,reply:send,_done:None});
        assert!(record.queue(encode(&Request::new(id,method,&params)).unwrap()));
        drop(record);

        let (entered, at_flush) = oneshot::channel();
        let (release, resume) = oneshot::channel();
        let writer = tokio::spawn(writer_loop(HeldFlush {entered:Some(entered), resume:Some(resume)}, queued));
        tokio::time::timeout(timeout, async {
            tokio::select! {
                entry = at_flush => entry.expect("controlled writer dropped before flush"),
                answer = &mut received => panic!("{mode}: service pin refused before flush: {answer:?}"),
            }
        }).await.expect("controlled writer did not reach flush");
        let answer = |message_id: &str| json!({"message":{"id":message_id,"chat_id":"-42","direction":"in","sent_at":at}});
        let raw = match mode {
            "not-found" => json!({"jsonrpc":"2.0","id":id,"error":{"code":-32004,"message":"Synthetic not found","data":{"code":"NOT_FOUND"}}}).to_string(),
            "wrong-target" => json!({"jsonrpc":"2.0","id":id,"result":answer("99")}).to_string(),
            "deadline" => format!(r#"{{"jsonrpc":"2.0","id":{id},"\u0069d":{id},"result":{{}}}}"#),
            _ => json!({"jsonrpc":"2.0","id":id,"result":answer("10")}).to_string(),
        } + "\n";
        let (events, _) = mpsc::channel(1);
        let secrets: Arc<dyn SecretStore> = Arc::new(MemorySecretStore::new());
        reader_loop(conn.clone(),raw.as_bytes(),registry.clone(),secrets.clone(),events.clone()).await.unwrap();
        if mode == "deadline" {
            assert!(matches!(received.try_recv(), Err(oneshot::error::TryRecvError::Empty)));
            assert!(conn.ordinary_sends().contains_key(&id));
            conn.pending().get_mut(&id).unwrap().deadline = Instant::now() - Duration::from_secs(1);
            assert!(supervisor(&core,registry.clone()).sweep(&conn).is_none());
        }
        let response = tokio::time::timeout(timeout,received).await.unwrap().unwrap();
        match mode {
            "not-found" => assert_eq!(response.unwrap_err().code(),ErrorCode::NotFound),
            "wrong-target" => assert_eq!(response.unwrap_err().code(),ErrorCode::Internal),
            "deadline" => assert_eq!(response.unwrap_err().code(),ErrorCode::Timeout),
            _ => assert_eq!(response.unwrap(),answer("10")),
        }
        assert!(!conn.pending().contains_key(&id));
        assert!(!conn.ordinary_sends().contains_key(&id));
        assert!(fence.acquire("owner","-42",true).is_err());
        assert!(registry.sign_out_lanes.try_retire("fixture","owner").is_err());
        let late = format!("{}\n",json!({"jsonrpc":"2.0","id":id,"result":answer("10")}));
        reader_loop(conn.clone(),late.as_bytes(),registry.clone(),secrets,events).await.unwrap();
        assert!(!conn.ordinary_sends().contains_key(&id));

        assert!(conn.writer.try_send(Out::Close).is_ok());
        release.send(()).unwrap();
        assert!(tokio::time::timeout(timeout,writer).await.unwrap().unwrap().is_none());
        assert!(fence.acquire("owner","-42",true).is_ok());
        assert!(registry.sign_out_lanes.try_retire("fixture","owner").is_ok());
    }
    core.shutdown().await;
}

#[tokio::test]
async fn builtin_discovery_does_not_attest_a_live_shadow_run() {
    let (temp, core, registry, _conn, _frames) = known_active().await;
    let host = core.host();
    registry.update_account("fixture", "owner", |record| record.info.phase = AccountPhase::Stopped);
    registry.set_plugin_state("fixture", PluginState::Running {
        api_version: "1.2.0".into(), plugin_version: None, capabilities: Arc::new(Default::default()),
    });
    registry.update_account("fixture", "owner", |record| {
        record.info.wanted = true;
        record.info.phase = AccountPhase::Running;
    });
    assert!(host.running_account_token("fixture", "owner").is_some());
    let (commands, _receiver) = mpsc::channel(1);
    registry.lock().get_mut("fixture").unwrap().cmd = Some(commands);

    let bundled = temp.path().join("bundled/fixture");
    std::fs::create_dir_all(&bundled).unwrap();
    let shadow = temp.path().join("plugins/fixture");
    std::fs::copy(shadow.join("plugin.json"), bundled.join("plugin.json")).unwrap();
    std::fs::rename(shadow, temp.path().join("old-shadow")).unwrap();
    host.rescan();
    assert!(host.plugin("fixture").unwrap().info.builtin);
    assert!(!host.bundled_cache_writer("fixture"));
    assert!(host.bundled_cache_run("fixture", "owner").is_none());

    registry.revoke_account_run("fixture", "owner");
    registry.lock().get_mut("fixture").unwrap().cmd = None;
    host.rescan();
    assert!(host.bundled_cache_writer("fixture"));
    assert!(host.bundled_cache_run("fixture", "owner").is_none());
    registry.update_account("fixture", "owner", |record| record.info.phase = AccountPhase::Stopped);
    registry.set_plugin_state("fixture", PluginState::Running {
        api_version: "1.2.0".into(), plugin_version: None, capabilities: Arc::new(Default::default()),
    });
    registry.update_account("fixture", "owner", |record| {
        record.info.wanted = true;
        record.info.phase = AccountPhase::Running;
    });
    let run = host.bundled_cache_run("fixture", "owner").unwrap();
    assert!(!run.is_cancelled());
    registry.revoke_account_run("fixture", "owner");
    assert!(run.is_cancelled());
    core.shutdown().await;
}
