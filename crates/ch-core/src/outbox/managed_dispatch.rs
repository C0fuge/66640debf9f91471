//! One native managed send. No generic transport fallback or automatic replay.
use super::*;
use crate::{host::NativeProducer,managed_sources::SourceInput,
    runtime::{ManagedProofWriter,ManagedProofTransaction,NativeProofTicket,LogicalOwnerObservation}};
use ch_protocol::{dto::{Direction,MediaKind},methods::MessageResult};
use sha2::{Digest,Sha256};

// This is created only after the actual FULL exposed commit. It is non-Clone
// and derives the entire wire request from the retained canonical source intent.
pub(crate) struct ManagedPermit { grant:WireGrant,completion:Completion }
pub(crate) struct WireGrant {
    input:Arc<SourceInput>,producer:NativeProducer,params:serde_json::Value,stopped:CancellationToken,
    scheduled: Option<Arc<ScheduledFileFrame>>,
}
impl ManagedPermit {
    pub(crate) fn producer(&self)->&NativeProducer {&self.grant.producer}
    pub(crate) fn split(self)->(WireGrant,Completion) {(self.grant,self.completion)}
}
impl WireGrant {
    pub(crate) fn params(&self)->&serde_json::Value {&self.params}
    pub(crate) fn scheduled(&self) -> Option<Arc<ScheduledFileFrame>> { self.scheduled.clone() }
    pub(crate) fn publish(self,publish:impl FnOnce(&NativeProducer)->bool)->bool {
        if self.stopped.is_cancelled() || !self.producer.live() {return false;}
        self.input.with_publication(||!self.stopped.is_cancelled() && self.producer.live() && publish(&self.producer))
            .unwrap_or(false)
    }
}

#[derive(Clone)]
pub(super) struct Attempt {
    pub(super) id:i64,nonce:String,source:i64,stage:String,fingerprint:String,row:OutboxRow,
    owner:AccountRow,producer_nonce:String,releases_source:bool,
    origin:LogicalOwnerObservation,
    _send_lease:Arc<crate::clear_history::SendLease>,
}
#[derive(Clone)]
struct Publisher { changes:broadcast::Sender<OutboxChange>,bus:Option<ChangeBus>,wake:Option<Arc<Notify>> }
impl Publisher {
    fn for_row(inner:&Inner,row:&OutboxRow)->Self {
        Self {changes:inner.changes.clone(),bus:inner.bus.clone(),wake:inner.workers.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner).get(&row.account_id).map(|worker|worker.notify.clone())}
    }
    fn publish(&self,change:OutboxChange) {
        if let (Some(bus),OutboxChange::Ingested(applied))=(&self.bus,&change) {bus.publish_local("outbox",applied.clone());}
        let _=self.changes.send(change);
        if let Some(wake)=&self.wake {wake.notify_one();}
    }
}

// Test failure evidence only: fixed categories and numeric SQLite codes, never
// Display/Debug for payload-bearing errors, request data, paths or identities.
#[cfg(any(test, feature = "test-diagnostics"))]
pub(super) fn diagnose_local_failure(boundary:&'static str,error:&OutboxError) {
    let category=match error {
        OutboxError::AdmissionConflict=>"admission_conflict",OutboxError::ManagedUnavailable=>"managed_unavailable",
        OutboxError::Db(_)=>"database",OutboxError::Ingest(_)=>"ingest",OutboxError::Json(_)=>"json",
        OutboxError::Stopped=>"stopped",_=>"other",
    };
    let sqlite=match error {
        OutboxError::Db(ch_db::Error::Sqlite(error))=>Some(error),
        OutboxError::Ingest(IngestError::Db(ch_db::Error::Sqlite(error)))=>Some(error),_=>None,
    };
    eprintln!("managed dispatch local failure: boundary={boundary}; category={category}; sqlite_code={:?}; sqlite_no_rows={}",
        sqlite.and_then(|e|if let rusqlite::Error::SqliteFailure(code,_)=e {Some(code.extended_code)} else {None}),
        sqlite.is_some_and(|e|matches!(e,rusqlite::Error::QueryReturnedNoRows)));
}

#[cfg(any(test, feature = "test-diagnostics"))]
fn diagnose_writer_failure(error:&crate::runtime::ManagedProofError) {
    use crate::runtime::ManagedProofError as E;
    let category=match error {
        E::DurabilityUnavailable=>"durability_unavailable",E::Closed=>"closed",E::Busy=>"busy",
        E::ActiveTransaction=>"active_transaction",E::Database(_)=>"database",E::CommitUnknown(_)=>"commit_unknown",
        E::RollbackUnknown(_)=>"rollback_unknown",E::TaskFailed=>"task_failed",
    };
    let sqlite=match error {E::Database(ch_db::Error::Sqlite(e))|E::CommitUnknown(e)|E::RollbackUnknown(e)=>Some(e),_=>None};
    eprintln!("managed dispatch refused: boundary=attempt_writer; category={category}; sqlite_code={:?}; sqlite_no_rows={}",
        sqlite.and_then(|e|if let rusqlite::Error::SqliteFailure(code,_)=e {Some(code.extended_code)} else {None}),
        sqlite.is_some_and(|e|matches!(e,rusqlite::Error::QueryReturnedNoRows)));
}

pub(super) fn local_failure(inner:&Inner,row:OutboxRow,source:i64,ticket:NativeProofTicket) {
    let Some(context)=&inner.managed else {return;};
    let publisher=Publisher::for_row(inner,&row);
    let receipt=context.sources.proofs().submit_native(ticket,move|scope|->Result<Vec<OutboxChange>> {
        let tx=scope.transaction();
        let Some(current)=ch_db::get_outbox(tx,row.id)? else {return Ok(vec![]);};
        if current.params!=row.params || current.client_id!=row.client_id || current.account_id!=row.account_id
            || !matches!(current.state.as_str(),"queued"|"sending") {return Ok(vec![]);}
        let source_exists:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM managed_source WHERE id=?1
            AND client_id=?2 AND account_id=?3)",rusqlite::params![source,row.client_id,row.account_id],|r|r.get(0))
            .map_err(ch_db::Error::from)?;
        if !source_exists {return Ok(vec![]);}
        let error=serde_json::to_string(&Inner::unknown_outcome_error("managed dispatch could not establish a native result"))?;
        tx.execute("UPDATE outbox SET state='failed',last_error_json=?2,updated_at=?3 WHERE id=?1",
            rusqlite::params![row.id,error,now_millis()]).map_err(ch_db::Error::from)?;
        let current=ch_db::get_outbox(tx,row.id)?.ok_or(OutboxError::AdmissionConflict)?;
        Ok(vec![OutboxChange::Item(OutboxItem::from_row(&current))])
    });
    if let Ok(receipt)=receipt {tokio::spawn(async move {
        let result=receipt.await;
                #[cfg(test)]
                if !matches!(&result,Ok(Ok(Ok(_)))) {eprintln!("native managed proof did not commit: {result:?}");}
                if let Ok(Ok(Ok(changes)))=result {for change in changes {publisher.publish(change);}}
    });}
}

// Held by the actual native Pending/late-response observer, independently of
// RPC callers and Outbox task cancellation. Contains no Core/Outbox/FD/lease.
pub(crate) struct Completion {
    proofs:ManagedProofWriter,attempt:Attempt,publisher:Publisher,ticket:NativeProofTicket,
    producer:NativeProducer,target:crate::managed_sources::OwnerBarriers,
    activity: Mutex<Option<Arc<scheduled_file::SettlementActivity>>>,
}
#[derive(Debug)]
struct MatchingNativeReceipt {source:i64,dispatch:i64,nonce:String,digest:String,message:String,
    evidence:Option<RetirementEvidence>}
#[derive(Debug)]
struct Settlement {changes:Vec<OutboxChange>,matched:Option<MatchingNativeReceipt>}
impl Settlement {fn unchanged()->Self {Self {changes:vec![],matched:None}}}
#[cfg(test)]
impl Completion {
    // Exercise the real Host observer and proof reservation in isolation, with
    // no durable dispatch row (the App integration fixture covers settlement).
    pub(crate) fn for_recording_transport_test(core: &crate::runtime::Core, producer: NativeProducer,
        kind: crate::managed_stage::RecordingKind) -> Self {
        let proofs = core.managed_proofs().clone();
        let ticket = proofs.reserve_native().unwrap();
        let db = core.open_db().unwrap();
        let owner = ch_db::get_account(db.conn(), producer.account()).unwrap().unwrap();
        let send_lease = core.ingest().shared_ingest().lock().unwrap().ordinary_send_fence()
            .send(producer.account(), "chat").unwrap();
        let row = OutboxRow { id: -1, chat_id: "chat".into(), account_id: owner.account_id.clone(),
            params: serde_json::json!({"kind":kind.file_kind()}), ..Default::default() };
        let attempt = Attempt { id: -1, nonce: "transport-test".into(), source: -1,
            stage: "transport-test".into(), fingerprint: String::new(), row, owner,
            producer_nonce: producer.nonce().into(), releases_source: false, origin: producer.origin(),
            _send_lease: Arc::new(send_lease) };
        let publisher = Publisher { changes: broadcast::channel(1).0, bus: None, wake: None };
        Self { proofs, attempt, publisher, ticket, producer, target: core.managed_sources().owner_barriers(),
            activity: Mutex::new(None) }
    }
}

impl Completion {
    pub(crate) fn timeout(&self) {
        Self {proofs:self.proofs.clone(),attempt:self.attempt.clone(),publisher:self.publisher.clone(),ticket:self.ticket.clone(),
            producer:self.producer.clone(),target:self.target.clone(),
            activity:Mutex::new(scheduled_text::lock(&self.activity).take())}
            .failure("unknown","native file reply timed out");
    }
    pub(crate) fn no_wire(self) {self.failure("no_wire","native frame was definitely not queued");}
    pub(crate) fn observe(self,result:std::result::Result<serde_json::Value,ch_protocol::ErrorObject>) {
        let Ok(value)=result else {self.failure("unknown","native file request failed; source readers remain unknown");return;};
        let digest=match serde_json::to_vec(&value) {
            Ok(bytes) if bytes.len()<=65536=>format!("{:x}",Sha256::digest(bytes)),
            Ok(_)=>{self.failure("unknown","native file response exceeds the bounded settlement budget");return;},
            Err(_)=>return,
        };
        let message=match validated_message(&self.attempt,&value) {
            Ok(message)=>message,
            Err(_)=>{self.failure("unknown","native file response did not match its canonical request");return;}
        };
        let activity = self.activity.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner);
        let attempt=self.attempt;let original=attempt.clone();let publisher=self.publisher;
        let producer=self.producer;let target=self.target;
        let receipt=self.proofs.submit_native(self.ticket,move|scope|settle(scope,&attempt,&message,&digest));
        if let Ok(receipt)=receipt {
            // Actual DB work is already counted. Only this correlated native
            // observer joins the original promise with its known FULL result.
            tokio::spawn(async move {
                let _activity = activity;
                let result=receipt.await;
                #[cfg(test)]
                if !matches!(&result,Ok(Ok(Ok(_)))) {eprintln!("native managed proof did not commit: {result:?}");}
                if let Ok(Ok(Ok(settled)))=result {
                    if let Some(matched)=settled.matched
                        && original.releases_source && producer.releases_source()
                        && producer.nonce()==original.producer_nonce && matched.source==original.source
                        && matched.dispatch==original.id && matched.nonce==original.nonce {
                            let observed=super::NativeSourceObservation {
                                stage:original.stage,source:matched.source,dispatch:matched.dispatch,
                                dispatch_nonce:matched.nonce,fingerprint:original.fingerprint,client:original.row.client_id,
                                producer,response_digest:matched.digest,message:matched.message,evidence:matched.evidence,
                            };
                            let _=target.observe_native(observed);
                    }
                    for change in settled.changes {publisher.publish(change);}
                }
            });
        }
    }

    fn failure(self,state:&'static str,reason:&'static str) {
        let activity = self.activity.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner);
        let attempt=self.attempt;let publisher=self.publisher;
        let receipt=self.proofs.submit_native(self.ticket,move|scope|->Result<Vec<OutboxChange>> {
            let tx=scope.transaction();
            let Some(row)=matching_attempt(tx,&attempt)? else {return Ok(vec![]);};
            tx.execute("UPDATE managed_dispatch SET state=?2,updated_at=?3 WHERE id=?1 AND state='exposed'",
                rusqlite::params![attempt.id,state,now_millis()]).map_err(ch_db::Error::from)?;
            if row.state==outbox_state::SENDING {
                let error=serde_json::to_string(&if state=="no_wire" {ErrorObject::new(ErrorCode::Internal,reason)}
                    else {Inner::unknown_outcome_error(reason)})?;
                tx.execute("UPDATE outbox SET last_error_json=?2,updated_at=?3,
                    state='failed' WHERE id=?1",
                    rusqlite::params![row.id,error,now_millis()]).map_err(ch_db::Error::from)?;
                let row=ch_db::get_outbox(tx,row.id)?.ok_or(OutboxError::AdmissionConflict)?;
                let mut changes=Vec::new();
                if let Some(delivery)=Inner::set_echo_delivery_in(tx,&row,"failed")? {changes.push(OutboxChange::Ingested(delivery));}
                changes.push(OutboxChange::Item(OutboxItem::from_row(&row)));
                return Ok(changes);
            }
            Ok(vec![])
        });
        if let Ok(receipt)=receipt {tokio::spawn(async move {
            let _activity = activity;
            let result=receipt.await;
                #[cfg(test)]
                if !matches!(&result,Ok(Ok(Ok(_)))) {eprintln!("native managed proof did not commit: {result:?}");}
                if let Ok(Ok(Ok(changes)))=result {for change in changes {publisher.publish(change);}}
        });}
    }
}

fn validated_message(attempt:&Attempt,value:&serde_json::Value)->Result<ch_protocol::dto::Message> {
    let result:MessageResult=serde_json::from_value(value.clone())?;
    let mut message=result.message;
    let expected=match attempt.row.params.get("kind").and_then(serde_json::Value::as_str) {
        Some("photo")=>MediaKind::Photo,Some("document")=>MediaKind::Document,
        Some("video")=>MediaKind::Video,Some("voice")=>MediaKind::Voice,Some("video_note")=>MediaKind::VideoNote,
        _=>return Err(OutboxError::AdmissionConflict),
    };
    let schedule_at = attempt.row.params.get("schedule_at");
    let matches_scheduled_reply = match (attempt.row.params.pointer("/reply_to/message_id"), &message.reply_to) {
        (None, None) => true,
        (Some(expected), Some(reply)) => expected.as_str() == Some(reply.message_id.as_str())
            && reply.chat_id.as_ref().is_none_or(|chat| chat == &attempt.row.chat_id)
            && reply.quote_text.is_none() && reply.quote_entities.is_none() && reply.quote_offset.is_none(),
        _ => false,
    };
    let scheduled_receipt_valid = schedule_at.is_none_or(|date| {
        date.as_str().and_then(|date| ch_protocol::common::Timestamp::parse(date).ok()) == Some(message.sent_at)
            && message.is_scheduled == Some(true)
            && scheduled_file_id(&message.id)
            && message.text.as_deref().unwrap_or_default() == attempt.row.params["caption"].as_str().unwrap_or_default()
            && message.media.as_ref().is_some_and(|media| media.has_spoiler == (attempt.row.params["spoiler"] == true))
            && matches_scheduled_reply && message.forward_from.is_none() && message.grouped_id.is_none()
            && message.entities.as_ref().is_none_or(Vec::is_empty)
            && message.action.is_none() && message.poll.is_none() && message.location.is_none()
            && message.contact_card.is_none() && message.dice.is_none()
            && !matches!(message.delivery, Some(ch_protocol::dto::Delivery::Sending | ch_protocol::dto::Delivery::Failed))
    });
    if !scheduled_receipt_valid || (schedule_at.is_none() && message.is_scheduled == Some(true))
        || message.id.is_empty() || message.id.len()>4096 || message.id.starts_with("local:") || message.direction!=Direction::Out
        || message.chat_id!=attempt.row.chat_id || message.topic_id!=attempt.row.topic_id
        || message.media.as_ref().is_none_or(|media|media.kind!=expected)
        || matches!(expected, MediaKind::Voice | MediaKind::VideoNote)
            && attempt.row.params.pointer("/reply_to/message_id").and_then(serde_json::Value::as_str)
                != message.reply_to.as_ref().map(|reply| reply.message_id.as_str())
        || matches!(expected, MediaKind::Voice | MediaKind::VideoNote)
            && message.reply_to.as_ref().and_then(|reply| reply.chat_id.as_ref())
                .is_some_and(|chat| chat != &attempt.row.chat_id)
    {return Err(OutboxError::AdmissionConflict);}
    // Settlement is DB-only, including after a storage generation was revoked.
    // Do not call the normal filesystem-backed output filter on new cache paths.
    // Existing cache knowledge is preserved by the ordinary sparse media merge.
    if let Some(media)=&mut message.media {media.path=None;media.thumb_path=None;}
    if let Some(preview)=&mut message.link_preview {
        preview.thumb_path=None;
        if let Some(media)=&mut preview.media {media.path=None;media.thumb_path=None;}
    }
    Ok(message)
}

fn settle(scope:&ManagedProofTransaction<'_,'_>,attempt:&Attempt,message:&ch_protocol::dto::Message,
    digest:&str)->Result<Settlement> {
    let tx=scope.transaction();
    let Some(row)=matching_attempt(tx,attempt)? else {return Ok(Settlement::unchanged());};
    let ids=vec![message.id.clone()];
    let state:String=tx.query_row("SELECT state FROM managed_dispatch WHERE id=?1",[attempt.id],|r|r.get(0))
        .map_err(ch_db::Error::from)?;
    if !matches!(state.as_str(),"exposed"|"unknown"|"positive") {return Ok(Settlement::unchanged());}
    if state=="positive" {
        let (stored_ids,stored_digest):(Option<String>,Option<String>)=tx.query_row(
            "SELECT result_ids_json,response_digest FROM managed_dispatch WHERE id=?1",[attempt.id],|r|Ok((r.get(0)?,r.get(1)?)))
            .map_err(ch_db::Error::from)?;
        if stored_ids.as_deref()!=Some(serde_json::to_string(&ids)?.as_str()) || stored_digest.as_deref()!=Some(digest) {
            return Err(OutboxError::AdmissionConflict);
        }
        return Ok(Settlement::unchanged());
    }
    if super::is_scheduled_file_row(&row) {
        return settle_scheduled(tx, attempt, &row, &ids, digest);
    }
    let mut changes=Vec::new();
    // Handle already-adopted exact Sent BEFORE the ordinary Sending-only guard.
    if row.state==outbox_state::SENT {
        if row.result_message_ids.as_ref()!=Some(&ids) {return Ok(Settlement::unchanged());}
    } else if row.state==outbox_state::SENDING || (row.state==outbox_state::FAILED
        && row.last_error.as_ref().is_some_and(|error|error["data"]["reason"]=="outcome_unknown")) {
        let Some(echo_id)=row.echo_message_id else {return Ok(Settlement::unchanged());};
        let Some(mut echo)=ch_db::get_message_by_id(tx,echo_id)? else {return Ok(Settlement::unchanged());};
        let Some(conversation)=ch_db::get_conversation_by_id(tx,echo.conversation_id)? else {return Ok(Settlement::unchanged());};
        if conversation.account_id!=row.account_id || conversation.chat_id!=row.chat_id
            || echo.topic_id!=row.topic_id || conversation.is_gone {return Ok(Settlement::unchanged());}
        if echo.message_id!=format!("local:{}",row.client_id) && echo.message_id!=message.id {return Ok(Settlement::unchanged());}
        let original_echo=echo.clone();
        tx.execute_batch("SAVEPOINT managed_native_projection").map_err(ch_db::Error::from)?;
        let projected=(||->Result<Vec<OutboxChange>> {
            if ch_db::history_message_suppressed(tx,conversation.id,&message.id,false)? {
                return Err(OutboxError::AdmissionConflict);
            }
            let mut projected=Vec::new();
            let mut applied=Applied {account_id:row.account_id.clone(),event:"local.send_file".into(),..Default::default()};
            if echo.message_id==format!("local:{}",row.client_id) {
                if ch_db::get_message(tx,conversation.id,&message.id)?.is_some() {
                    scope.ingest().delete_messages(tx,&row.account_id,Some(&row.chat_id),&[echo.message_id],
                        "me",false,now_millis(),&mut applied)?;
                } else {
                    echo.message_id.clone_from(&message.id);ch_db::update_message(tx,&echo)?;
                }
            }
            scope.ingest().upsert_messages(tx,&attempt.owner.plugin_id,&row.account_id,std::slice::from_ref(message),
                now_millis(),&mut applied)?;
            let remote=ch_db::get_message(tx,conversation.id,&message.id)?.ok_or(OutboxError::AdmissionConflict)?;
            ch_db::set_outbox_echo(tx,row.id,Some(remote.id))?;
            ch_db::set_outbox_sent(tx,row.id,&ids)?;
            let updated=ch_db::get_outbox(tx,row.id)?.ok_or(OutboxError::AdmissionConflict)?;
            projected.push(OutboxChange::Ingested(applied));
            if let Some(delivery)=Inner::set_echo_delivery_in(tx,&updated,"sent")? {projected.push(OutboxChange::Ingested(delivery));}
            projected.push(OutboxChange::Item(OutboxItem::from_row(&updated)));
            Ok(projected)
        })();
        match projected {
            Ok(projected)=> {
                tx.execute_batch("RELEASE managed_native_projection").map_err(ch_db::Error::from)?;
                changes=projected;
            },
            Err(error)=> {
                tx.execute_batch("ROLLBACK TO managed_native_projection; RELEASE managed_native_projection")
                    .map_err(ch_db::Error::from)?;
                tracing::warn!(error=%error,"canonical native projection refused; preserving scoped observation");
                changes=projection_unavailable(tx,&row,&original_echo)?;
            },
        }
    } else {return Ok(Settlement::unchanged());}
    record_dispatch_result(tx, attempt, &ids, digest)?;
    let current=ch_db::get_outbox(tx,row.id)?.ok_or(OutboxError::AdmissionConflict)?;
    super::sent_history::record(tx,attempt.id,digest,&current)?;
    // Descriptive readback, not a Source/FD-close factory. A successful native
    // observation with failed canonical projection cannot supply this match.
    let matched=if attempt.releases_source {
        let current=ch_db::get_outbox(tx,row.id)?.ok_or(OutboxError::AdmissionConflict)?;
        let exact = source_release_confirmed(tx, attempt, &ids, digest)?;
        if exact && current.state==outbox_state::SENT && current.result_message_ids.as_ref()==Some(&ids) {
            Some(MatchingNativeReceipt {source:attempt.source,dispatch:attempt.id,nonce:attempt.nonce.clone(),
                digest:digest.into(),message:message.id.clone(),
                evidence:super::native_canonical::capture(tx,&current,&message.id)?.map(RetirementEvidence::History)})
        } else {None}
    } else {None};
    Ok(Settlement {changes,matched})
}


// The queue receipt plus the same original native reader-closure policy can
// authorize a separate retirement mode, without visiting History.
fn settle_scheduled(tx: &rusqlite::Connection, attempt: &Attempt, row: &OutboxRow,
    ids: &[String], digest: &str) -> Result<Settlement> {
    if row.echo_message_id.is_some() || attempt.origin.is_revoked()
        || !(row.state == outbox_state::SENDING || row.state == outbox_state::FAILED
            && row.last_error.as_ref().is_some_and(|error| error["data"]["reason"] == "outcome_unknown"))
    {
        return Ok(Settlement::unchanged());
    }
    ch_db::set_outbox_sent(tx, row.id, ids)?;
    record_dispatch_result(tx, attempt, ids, digest)?;
    let confirmed = ch_db::get_outbox(tx, row.id)?.ok_or(OutboxError::AdmissionConflict)?;
    let item = OutboxItem::from_row(&confirmed);
    let schedule_at = item.schedule_at.ok_or(OutboxError::AdmissionConflict)?;
    if item.state != OutboxState::Sent || item.echo_message_id.is_some()
        || item.result_message_ids.as_deref() != Some(ids) || ids.len() != 1 || !scheduled_file_id(&ids[0])
    {
        return Err(OutboxError::AdmissionConflict);
    }
    super::sent_history::record(tx, attempt.id, digest, &confirmed)?;
    let matched = source_release_confirmed(tx, attempt, ids, digest)?.then(|| MatchingNativeReceipt {
        source: attempt.source, dispatch: attempt.id, nonce: attempt.nonce.clone(), digest: digest.into(),
        message: ids[0].clone(), evidence: Some(RetirementEvidence::Scheduled { outbox: row.id, schedule_at }),
    });
    Ok(Settlement { changes: vec![OutboxChange::Item(item)], matched })
}

// A logical receipt is independent of the original producer's reader-closure promise.
fn record_dispatch_result(tx: &rusqlite::Connection, attempt: &Attempt, ids: &[String], digest: &str) -> Result<()> {
    tx.execute("UPDATE managed_dispatch SET state=?5,result_ids_json=?2,response_digest=?3,
        updated_at=?4 WHERE id=?1", rusqlite::params![attempt.id, serde_json::to_string(ids)?, digest, now_millis(),
            if attempt.releases_source { "positive" } else { "unknown" }]).map_err(ch_db::Error::from)?;
    if attempt.releases_source {
        tx.execute("UPDATE managed_source SET settled_dispatch_id=?2,updated_at=?3 WHERE id=?1",
            rusqlite::params![attempt.source, attempt.id, now_millis()]).map_err(ch_db::Error::from)?;
    }
    if attempt.origin.is_revoked() { return Err(OutboxError::AdmissionConflict); }
    Ok(())
}

fn source_release_confirmed(tx: &rusqlite::Connection, attempt: &Attempt, ids: &[String], digest: &str) -> Result<bool> {
    if !attempt.releases_source { return Ok(false); }
    Ok(tx.query_row("SELECT EXISTS(SELECT 1 FROM managed_source s JOIN managed_dispatch d ON d.id=s.settled_dispatch_id
        WHERE s.id=?1 AND s.state='retained' AND d.id=?2 AND d.source_id=s.id AND d.nonce=?3
          AND d.state='positive' AND d.source_release='on_success' AND d.response_digest=?4 AND d.result_ids_json=?5)",
        rusqlite::params![attempt.source, attempt.id, attempt.nonce, digest, serde_json::to_string(ids)?], |row| row.get(0))
        .map_err(ch_db::Error::from)?)
}

// A failed consumer projection does not erase a previously authenticated native
// observation. These scoped status writes never rewrite media/ref-bearing slots.
fn projection_unavailable(tx:&rusqlite::Connection,row:&OutboxRow,echo:&ch_db::MessageRow)
    ->Result<Vec<OutboxChange>> {
    let error=serde_json::to_string(&ErrorObject::new(ErrorCode::Internal,
        "Delivery status is incomplete. Reload before trying again.")
        .with_data(|data|data.reason=Some("outcome_unknown".into())))?;
    let now=now_millis();
    let changed=tx.execute("UPDATE outbox SET state='failed',last_error_json=?2,updated_at=?3
        WHERE id=?1 AND client_id=?4 AND account_id=?5",
        rusqlite::params![row.id,error,now,row.client_id,row.account_id]).map_err(ch_db::Error::from)?;
    if changed!=1 {return Err(OutboxError::AdmissionConflict);}
    let delivery=tx.execute("UPDATE message SET delivery='failed',updated_at=?2
        WHERE id=?1 AND conversation_id=?3 AND message_id=?4 AND topic_id IS ?7
        AND (delivery IS NULL OR delivery IN ('sending','failed'))
        AND EXISTS(SELECT 1 FROM conversation c WHERE c.id=?3 AND c.account_id=?5 AND c.chat_id=?6 AND c.is_gone=0)",
        rusqlite::params![echo.id,now,echo.conversation_id,echo.message_id,row.account_id,row.chat_id,row.topic_id])
        .map_err(ch_db::Error::from)?;
    let mut changes=Vec::new();
    if delivery!=0 {changes.push(OutboxChange::Ingested(Applied {
        account_id:row.account_id.clone(),event:"local.delivery_failed".into(),
        changes:vec![Change::MessagesUpserted {chat_id:row.chat_id.clone(),created:vec![],updated:vec![echo.message_id.clone()]}],
        ..Default::default()
    }));}
    let updated=ch_db::get_outbox(tx,row.id)?.ok_or(OutboxError::AdmissionConflict)?;
    changes.push(OutboxChange::Item(OutboxItem::from_row(&updated)));Ok(changes)
}

pub(super) fn matching_attempt(conn:&rusqlite::Connection,attempt:&Attempt)->Result<Option<OutboxRow>> {
    if attempt.origin.is_revoked() {return Ok(None);}
    let Some(row)=ch_db::get_outbox(conn,attempt.row.id)? else {return Ok(None);};
    if row.account_id!=attempt.row.account_id || row.client_id!=attempt.row.client_id
        || row.kind!="send_file" || row.method!="messages.send_file" || row.params!=attempt.row.params
        || row.chat_id!=attempt.row.chat_id || row.topic_id!=attempt.row.topic_id {return Ok(None);}
    let matched:bool=conn.query_row("SELECT EXISTS(SELECT 1 FROM managed_dispatch d
        JOIN managed_source s ON s.id=d.source_id JOIN managed_producer p ON p.id=d.producer_id
        JOIN managed_outbox_dispatch current ON current.dispatch_id=d.id
        JOIN account a ON a.account_id=s.account_id
        WHERE d.id=?1 AND d.nonce=?2 AND d.source_id=?3 AND d.outbox_id=?4 AND d.client_id=?5
        AND d.method='messages.send_file' AND d.params_json=?6 AND d.source_fingerprint=?7
        AND d.source_release IS ?12 AND p.nonce=?8 AND current.outbox_id=?4
        AND s.fingerprint_json=?7 AND s.intent_json=?6 AND s.client_id=?5
        AND s.account_id=?9 AND s.plugin_id=?10 AND s.account_created_at=?11
        AND a.plugin_id=?10 AND a.created_at=?11)",
        rusqlite::params![attempt.id,attempt.nonce,attempt.source,row.id,row.client_id,
            serde_json::to_string(&row.params)?,attempt.fingerprint,attempt.producer_nonce,
            attempt.owner.account_id,attempt.owner.plugin_id,attempt.owner.created_at,
            attempt.releases_source.then_some("on_success")],|r|r.get(0))
        .map_err(ch_db::Error::from)?;
    Ok(matched.then_some(row))
}

pub(super) async fn dispatch(inner:Arc<Inner>,row:OutboxRow,input:SourceInput,
    ticket:NativeProofTicket,cancel:CancellationToken,request_id:Arc<OnceLock<i64>>,
    schedule: Option<Arc<FileSchedule>>) -> Result<()> {
    let context=inner.managed.clone().ok_or(OutboxError::ManagedUnavailable)?;
    let identity=input.identity().clone();let observation=input.owner().clone();
    let owner=observation.owner().clone();
    let request = identity.request().map_err(|_| OutboxError::AdmissionConflict)?;
    let canonical = request.params(&owner.account_id, &identity.manifest().client_id);
    if row.params!=canonical || row.account_id!=owner.account_id || row.client_id!=identity.manifest().client_id
        || row.kind!="send_file" || row.method!="messages.send_file" || row.state!=outbox_state::QUEUED {
        return Err(OutboxError::AdmissionConflict);
    }
    let producer = if let Some(original) = &schedule {
        if !original.live() || !original.matches(&observation, &request, identity.manifest()) {
            return Err(OutboxError::AdmissionConflict);
        }
        original.producer().clone()
    } else {
        if super::is_scheduled_file_row(&row) { return Err(OutboxError::ManagedUnavailable); }
        let Ok(producer) = context.host.source_producer(&owner.plugin_id, &owner.account_id).await else {
            // No live original native producer means no wire or raw fallback.
            return Ok(());
        };
        producer
    };
    if producer.account()!=owner.account_id || producer.plugin()!=owner.plugin_id || !producer.live() {
        return Err(OutboxError::AdmissionConflict);
    }
    if identity.manifest().recording_kind().is_some_and(|kind| !producer.supports_recording(kind)) {
        return Err(OutboxError::ManagedUnavailable);
    }
    if canonical["silent"] == true && !producer.supports_silent() {
        return Err(OutboxError::ManagedUnavailable);
    }
    let scope=context.host.file_admission_scope(&owner.plugin_id,&owner.account_id,&canonical,identity.manifest().size)
        .map_err(|_error| {
            #[cfg(any(test, feature = "test-diagnostics"))] eprintln!("managed dispatch refused: boundary=host_admission; rpc_code={:?}; shutting_down={}",
                _error.error_code().map(|code|code.numeric()),matches!(_error,crate::host::HostError::ShuttingDown));
            OutboxError::ManagedUnavailable
        })?;
    let issuer=context.accounts.host_storage_view().map_err(|_error| {
        #[cfg(any(test, feature = "test-diagnostics"))] eprintln!("managed dispatch refused: boundary=storage_view");
        OutboxError::ManagedUnavailable
    })?;
    let expected=identity.clone();let original=observation.clone();
    let stopped=context.sources.stopped();let stopped_work=stopped.clone();let native=producer.clone();
    let runtime=tokio::runtime::Handle::current();
    context.sources.lookups().run(move||->Result<()> {
        let binding=runtime.block_on(issuer.reacquire(&original,&stopped_work)).map_err(|_error| {
            #[cfg(any(test, feature = "test-diagnostics"))] eprintln!("managed dispatch refused: boundary=storage_reacquire");
            OutboxError::ManagedUnavailable
        })?;
        crate::managed_stage::VerifiedStageBinding::check_retained(&binding,&expected,|_| {
            if stopped_work.is_cancelled() || !native.live() {Err(crate::managed_stage::Error::Cancelled)} else {Ok(())}
        }).map_err(|_error| {
            // managed_stage::Error has only fixed, payload-free variants.
            #[cfg(any(test, feature = "test-diagnostics"))] eprintln!("managed dispatch refused: boundary=retained_verification; category={_error:?}");
            OutboxError::ManagedUnavailable
        })
    }).await.map_err(|_error| {
        // managed_sources::Error has only fixed, payload-free variants.
        #[cfg(any(test, feature = "test-diagnostics"))] eprintln!("managed dispatch refused: boundary=lookup_worker; category={_error:?}");
        OutboxError::ManagedUnavailable
    })??;
    // All actual byte descriptors, flocks and storage read guards are closed now.
    let core_nonce=context.sources.core_nonce().ok_or(OutboxError::ManagedUnavailable)?.to_owned();
    let fingerprint=identity.to_persisted_json().map_err(|_|OutboxError::AdmissionConflict)?;
    let source=input.id();let original=observation;let native=producer.clone();let stop=stopped.clone();
    let expected=row.clone();
    let dispatch_schedule = schedule.clone();
    let attempt=context.sources.proofs().with_transaction(move|full|->Result<Attempt> {
        let tx=full.transaction();
        let send_lease=Arc::new(full.ingest().ordinary_send_fence().send(&expected.account_id,&expected.chat_id)?);
        let current=ch_db::get_outbox(tx,expected.id)?.ok_or(OutboxError::AdmissionConflict)?;
        if current.client_id!=expected.client_id || current.params!=canonical || current.kind!="send_file"
            || current.method!="messages.send_file" || current.state!=outbox_state::QUEUED
            || current.chat_id!=expected.chat_id || current.topic_id!=expected.topic_id
            || current.account_id!=owner.account_id || stop.is_cancelled() || !native.live()
        {return Err(OutboxError::AdmissionConflict);}
        original.check(tx).map_err(|_|OutboxError::AdmissionConflict)?;
        scope.check().map_err(|_|OutboxError::ManagedUnavailable)?;
        let current_owner=ch_db::get_account(tx,&owner.account_id)?.ok_or(OutboxError::AdmissionConflict)?;
        if !current_owner.enabled {return Err(OutboxError::ManagedUnavailable);}
        let history_target = if let Some(schedule) = &dispatch_schedule {
            if current.echo_message_id.is_some() || !schedule.check(tx) {
                return Err(OutboxError::AdmissionConflict);
            }
            None
        } else {
            let echo=current.echo_message_id.and_then(|id|ch_db::get_message_by_id(tx,id).ok().flatten())
                .ok_or(OutboxError::AdmissionConflict)?;
            let target=ch_db::get_conversation_by_id(tx,echo.conversation_id)?.ok_or(OutboxError::AdmissionConflict)?;
            if echo.message_id!=format!("local:{}",current.client_id) || echo.topic_id!=current.topic_id
                || target.account_id!=owner.account_id || target.chat_id!=current.chat_id || target.is_gone
                || target.can_post==Some(false) {return Err(OutboxError::AdmissionConflict);}
            if let Some(topic)=&current.topic_id
                && !ch_db::get_topic(tx,target.id,topic)?.is_some_and(|topic|!topic.closed && !topic.is_gone)
            {return Err(OutboxError::AdmissionConflict);}
            Some(target)
        };
        if !identity.manifest().check_reply(tx)? {
            return Err(OutboxError::AdmissionConflict);
        }
        let intent=serde_json::to_string(&canonical)?;
        let stored:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM managed_source WHERE id=?1
            AND stage_id=?2 AND client_id=?3 AND account_id=?4 AND plugin_id=?5 AND account_created_at=?6
            AND fingerprint_json=?7 AND intent_json=?8 AND path=?9 AND state='retained')",
            rusqlite::params![source,identity.manifest().stage_id,current.client_id,owner.account_id,owner.plugin_id,
                owner.created_at,fingerprint,intent,identity.path().to_str()],|r|r.get(0)).map_err(ch_db::Error::from)?;
        if !stored {return Err(OutboxError::AdmissionConflict);}
        let previous:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM managed_dispatch WHERE source_id=?1)",
            [source],|r|r.get(0)).map_err(ch_db::Error::from)?;
        if previous {return Err(OutboxError::ManagedUnavailable);}
        tx.execute("INSERT INTO managed_producer(nonce,core_nonce,platform,native_pid)
            VALUES(?1,?2,?3,?4) ON CONFLICT(nonce) DO NOTHING",
            rusqlite::params![native.nonce(),core_nonce,std::env::consts::OS,native.native_pid()]).map_err(ch_db::Error::from)?;
        let producer:i64=tx.query_row("SELECT id FROM managed_producer WHERE nonce=?1 AND core_nonce=?2
            AND native_pid=?3 AND platform=?4 AND state='unresolved'",
            rusqlite::params![native.nonce(),core_nonce,native.native_pid(),std::env::consts::OS],|r|r.get(0))
            .map_err(ch_db::Error::from)?;
        let nonce:String=tx.query_row("SELECT lower(hex(randomblob(16)))",[],|r|r.get(0)).map_err(ch_db::Error::from)?;
        let now=now_millis();
        let releases_source = native.releases_source();
        tx.execute("INSERT INTO managed_dispatch(nonce,source_id,producer_id,outbox_id,client_id,method,
            params_json,source_fingerprint,source_release,state,created_at,updated_at)
            VALUES(?1,?2,?3,?4,?5,'messages.send_file',?6,?7,?9,'exposed',?8,?8)",
            rusqlite::params![nonce,source,producer,current.id,current.client_id,intent,fingerprint,now,
                releases_source.then_some("on_success")]).map_err(ch_db::Error::from)?;
        let id=tx.last_insert_rowid();
        tx.execute("INSERT INTO managed_outbox_dispatch(outbox_id,dispatch_id) VALUES(?1,?2)",
            rusqlite::params![current.id,id]).map_err(ch_db::Error::from)?;
        tx.execute("UPDATE outbox SET state='sending',attempts=attempts+1,last_error_json=NULL,
            next_attempt_at=NULL,updated_at=?2 WHERE id=?1",rusqlite::params![current.id,now]).map_err(ch_db::Error::from)?;
        // Final original lifetime/owner check, still before FULL commit.
        original.check(tx).map_err(|_|OutboxError::AdmissionConflict)?;
        scope.check().map_err(|_|OutboxError::ManagedUnavailable)?;
        if let Some(schedule) = &dispatch_schedule {
            if !schedule.check(tx) { return Err(OutboxError::AdmissionConflict); }
        } else if let Some(target) = history_target {
            if !ch_db::get_account(tx,&owner.account_id)?.is_some_and(|owner|owner.enabled)
                || !ch_db::get_conversation_by_id(tx,target.id)?.is_some_and(|latest|
                    latest.created_at==target.created_at && latest.account_id==target.account_id
                    && latest.chat_id==target.chat_id && latest.kind==target.kind && !latest.is_gone && latest.can_post!=Some(false))
            {return Err(OutboxError::AdmissionConflict);}
            if let Some(topic)=&current.topic_id
                && !ch_db::get_topic(tx,target.id,topic)?.is_some_and(|topic|!topic.closed && !topic.is_gone)
            {return Err(OutboxError::AdmissionConflict);}
        }
        if stop.is_cancelled() || !native.live() {return Err(OutboxError::ManagedUnavailable);}
        Ok(Attempt {_send_lease:send_lease,id,nonce,source,stage:identity.manifest().stage_id.clone(),fingerprint,row:current,owner,producer_nonce:native.nonce().into(),
            releases_source,origin:native.origin()})
    }).await.map_err(|_error| {
        #[cfg(any(test, feature = "test-diagnostics"))] diagnose_writer_failure(&_error);
        OutboxError::ManagedUnavailable
    })?.inspect_err(|_error| {
        #[cfg(any(test, feature = "test-diagnostics"))] diagnose_local_failure("attempt_domain",_error);
    })?;
    let input = Arc::new(input);
    let scheduled = schedule.map(|original| Arc::new(ScheduledFileFrame::new(&inner, original,
        attempt.clone(), input.clone(), stopped.clone())));
    let publisher = Publisher::for_row(&inner, &row);
    let activity = scheduled.as_ref().map(|_| scheduled_file::SettlementActivity::register(&inner, &row, publisher.wake.clone()));
    let completion=Completion {proofs:context.sources.proofs().clone(),attempt,ticket,publisher,
        producer:producer.clone(),target:context.sources.owner_barriers(),activity:Mutex::new(activity)};
    let permit=ManagedPermit {grant:WireGrant {input,producer,params:row.params,stopped,scheduled},completion};
    #[cfg(test)]
    {
        let checkpoint=inner.managed_checkpoint.lock().unwrap().clone();
        if let Some(checkpoint)=checkpoint {
            tokio::task::spawn_blocking(move||checkpoint("native-before-frame")).await
                .map_err(|_|OutboxError::ManagedUnavailable)?;
        }
    }
    // The native Pending owns completion even when this waiter/task is dropped.
    let _=context.host.call_managed(permit,cancel,request_id).await;
    Ok(())
}
