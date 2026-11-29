//! One current, actual native response observation. No reader/FS/retirement grant.
use crate::{host::NativeProducer,managed_stage::StageIdentity,runtime::AccountStorageObservation};

// Only the actual managed response observer creates this after its known FULL
// matching settlement. No Clone/serde/public constructor or recovered-row route.
pub(crate) struct NativeSourceObservation {
    pub(super) stage:String,pub(super) source:i64,pub(super) dispatch:i64,
    pub(super) dispatch_nonce:String,pub(super) fingerprint:String,pub(super) client:String,
    pub(super) canonical:Option<super::native_canonical::NativeCanonicalRefs>,
    pub(super) producer:NativeProducer,pub(super) response_digest:String,pub(super) message:String,
}
impl NativeSourceObservation {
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
            && self.canonical.as_ref().is_none_or(|canonical|canonical.consistent(identity))
    }
}
