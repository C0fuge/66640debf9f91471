//! One current, actual native response observation. No reader/FS/retirement grant.
use crate::{host::NativeProducer, managed_stage::StageIdentity, runtime::AccountStorageObservation};
use super::{OutboxError, OutboxRequest, native_canonical::NativeCanonicalRefs};

#[derive(Debug, serde::Serialize)]
#[serde(untagged)]
pub(crate) enum RetirementEvidence {
    History(NativeCanonicalRefs),
    Scheduled { outbox: i64, schedule_at: i64 },
}

impl RetirementEvidence {
    pub(crate) fn outbox(&self) -> i64 {
        match self {
            Self::History(refs) => refs.outbox,
            Self::Scheduled { outbox, .. } => *outbox,
        }
    }

    fn consistent(&self, identity: &StageIdentity) -> bool {
        let Ok(OutboxRequest::SendFile(file)) = identity.request() else { return false; };
        match self {
            Self::History(refs) => file.schedule_at.is_none() && refs.consistent(identity),
            Self::Scheduled { outbox, schedule_at } => *outbox > 0 && identity.manifest().scope.plugin == "telegram"
                && file.schedule_at.is_some_and(|date| date.unix_millis() == *schedule_at),
        }
    }
}

// Only the actual managed response observer creates this after its known FULL
// matching settlement. No Clone/serde/public constructor or recovered-row route.
pub(crate) struct NativeSourceObservation {
    pub(super) stage:String,pub(super) source:i64,pub(super) dispatch:i64,
    pub(super) dispatch_nonce:String,pub(super) fingerprint:String,pub(super) client:String,
    pub(super) evidence:Option<RetirementEvidence>,
    pub(super) producer:NativeProducer,pub(super) response_digest:String,pub(super) message:String,
}
impl NativeSourceObservation {
    pub(crate) fn validate_receipt(&self,conn:&rusqlite::Connection,identity:&StageIdentity)->super::Result<()> {
        let receipt=super::sent_history::read(conn,&self.client)?.ok_or(OutboxError::AdmissionConflict)?;
        let evidence=self.evidence.as_ref().ok_or(OutboxError::AdmissionConflict)?;
        let m=identity.manifest();
        let matches_mode = match evidence {
            RetirementEvidence::History(refs) => receipt.item.echo_message_id == Some(refs.message)
                && receipt.item.schedule_at.is_none(),
            RetirementEvidence::Scheduled { schedule_at, .. } => receipt.item.echo_message_id.is_none()
                && receipt.item.schedule_at == Some(*schedule_at) && super::scheduled_file_id(&self.message),
        };
        if !matches_mode || !evidence.consistent(identity) || receipt.item.id!=evidence.outbox()
            || receipt.item.result_message_ids.as_deref()!=Some(std::slice::from_ref(&self.message))
            || receipt.plugin!=m.scope.plugin || receipt.birth!=m.scope.account_created
            || receipt.params!=identity.request().map_err(|_|OutboxError::AdmissionConflict)?.params(&m.scope.account,&m.client_id)
        {return Err(OutboxError::AdmissionConflict);}Ok(())
    }
    pub(crate) fn current(&self)->bool {self.producer.live()}
    pub(crate) fn evidence(&self)->Option<&RetirementEvidence> {self.evidence.as_ref()}
    pub(crate) fn dispatch(&self)->i64 {self.dispatch}
    pub(crate) fn dispatch_nonce(&self)->&str {&self.dispatch_nonce}
    pub(crate) fn producer_nonce(&self)->&str {self.producer.nonce()}
    pub(crate) fn response_digest(&self)->&str {&self.response_digest}
    pub(crate) fn message(&self)->&str {&self.message}
    pub(crate) fn stage(&self)->&str {&self.stage}
    // A negative consistency predicate only. Neither bool nor this observation
    // can open a source, settle local descriptors, retire files or free quota.
    pub(crate) fn matches_source(&self,id:i64,identity:&StageIdentity,owner:&AccountStorageObservation)->bool {
        let m=identity.manifest();
        self.source==id && self.dispatch>0 && self.stage==m.stage_id && self.client==m.client_id
            && crate::managed_stage::manifest::hex(&self.dispatch_nonce,32)
            && crate::managed_stage::manifest::hex(&self.response_digest,64)
            && !self.message.is_empty() && self.message.len()<=4096 && !self.message.starts_with("local:")
            && self.producer.releases_source() && !self.producer.origin().is_revoked()
            && self.producer.account()==m.scope.account && self.producer.plugin()==m.scope.plugin
            && owner.owner().account_id==m.scope.account && owner.owner().plugin_id==m.scope.plugin
            && owner.owner().created_at==m.scope.account_created && !owner.is_revoked()
            && identity.to_persisted_json().is_ok_and(|json|json==self.fingerprint)
            && self.evidence.as_ref().is_none_or(|evidence|evidence.consistent(identity))
    }
}
