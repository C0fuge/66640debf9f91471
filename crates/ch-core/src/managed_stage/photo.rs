//! Original-owned photo staging only. No transport permit, replay or release grant.
use super::{Error, Result, StagePublisher, VerifiedStageBinding, StageIdentity, PublicationIdentity,
    manifest::{Manifest, Phase, PhotoIntent, PhotoOperation, Fingerprint}};
use crate::{managed_sources::ManagedSources, runtime::{AccountStorageBinding, ManagedProofError}};
use ch_protocol::group_photo::GroupPhotoSource;
use serde::{Deserialize, Serialize};
use std::{fs::File, os::unix::fs::FileExt, path::Path, sync::Arc};

#[derive(Serialize)]
#[serde(rename_all="snake_case")]
pub(super) enum SourceKind { GroupPhoto }
impl<'de> Deserialize<'de> for SourceKind {
    fn deserialize<D:serde::Deserializer<'de>>(d:D)->std::result::Result<Self,D::Error> {
        if String::deserialize(d)?!="group_photo" {return Err(serde::de::Error::custom("invalid source kind"));}Ok(Self::GroupPhoto)
    }
}
/// The photo member of the durable source-intent union. Never an OutboxRequest.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SourceIntent {
    pub kind:SourceKind, pub attempt_id:String,
    #[serde(deserialize_with="photo_operation")]
    pub operation:PhotoOperation,
    pub account_id:String, pub chat_id:String, pub path:String,
}

fn photo_operation<'de,D:serde::Deserializer<'de>>(d:D)->std::result::Result<PhotoOperation,D::Error> {
    match String::deserialize(d)?.as_str() {"set"=>Ok(PhotoOperation::Set),"replace"=>Ok(PhotoOperation::Replace),_=>Err(serde::de::Error::custom("invalid photo operation"))}
}

/// Validated exact immutable bytes. Neither serde nor Clone, and no path-based reread.
/// A snapshot alone is not a native source permit or a current owner attestation.
pub struct PhotoSnapshot { bytes:Box<[u8]>, source:GroupPhotoSource }
impl PhotoSnapshot {
    pub fn bytes(&self)->&[u8] {&self.bytes}
    pub fn source(&self)->&GroupPhotoSource {&self.source}
}
/// A Ready photo verified under the actual Core storage/read/flock ownership.
/// It cannot enter the SendFile claim route.
pub struct VerifiedPhotoStage { proof:VerifiedStageBinding }
/// One known-durable Ready -> Claimed transition, never reconstructed from metadata.
pub struct PhotoStageClaim { proof:VerifiedStageBinding }
/// Known FULL Source registration, with the original FD/flock/ancestry/storage/read
/// owner and exact validated snapshot. Keep this SAME non-Clone owner through all
/// actual Host/native/callback work; dropping a Pending is not work settlement.
/// No dispatch, source_release, receipt, Source retirement or retry authority exists.
pub struct RetainedPhotoSource {
    proof:VerifiedStageBinding, identity:StageIdentity, snapshot:PhotoSnapshot, source_id:i64,
    proofs:crate::runtime::ManagedProofWriter,issuer:crate::runtime::HostStorageView,
    allocations:Arc<std::sync::Mutex<()>>,
    #[cfg(test)] transfer_checkpoint:Arc<std::sync::Mutex<Option<super::publisher::RetirementCheckpoint>>>,
}
impl VerifiedPhotoStage {
    pub(crate) fn recheck_photo_metadata(&self)->Result<()> {self.proof.recheck_ready()}
    pub fn manifest(&self)->&Manifest {self.proof.manifest()}
    pub fn path(&self)->std::path::PathBuf {self.proof.dir.path.join("bytes")}
    #[allow(dead_code)] // Private handoff for the subsequent Host source consumer.
    pub(crate) fn owner_binding(&self)->&AccountStorageBinding {&self.proof.owner}
    /// Original held descriptor only; bounds and physical identity are checked on both sides.
    fn read_range(&self,offset:u64,length:usize)->Result<Vec<u8>> {
        if length==0 || length>65536 || offset.checked_add(length as u64).is_none_or(|end|end>self.proof.manifest.size) {
            return Err(Error::Integrity);
        }
        self.proof.recheck_ready()?;
        let mut bytes=vec![0;length];self.proof.bytes.read_exact_at(&mut bytes,offset)?;
        self.proof.recheck_ready()?;Ok(bytes)
    }
}
impl PhotoStageClaim {
    pub fn manifest(&self)->&Manifest {self.proof.manifest()}
    #[allow(dead_code)] // Private handoff for the subsequent Host source consumer.
    pub(crate) fn owner_binding(&self)->&AccountStorageBinding {&self.proof.owner}
}
impl RetainedPhotoSource {
    /// Actual original held inode only. All physical checks precede immutable
    /// transfer; this grants no later Native filesystem feedback or new permit.
    pub(crate) fn recheck_photo_transfer(&self)->Result<()> {
        let _allocation=self.allocations.try_lock().map_err(|_|Error::Busy)?;
        #[cfg(test)] {
            let callback=self.transfer_checkpoint.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
            if let Some(callback)=callback {callback("photo_transfer")?;}
        }
        self.proof.recheck_ready()?;
        if self.source_id<=0 || !matches!(self.proof.manifest.phase,Phase::PhotoConsumed(_)) {
            return Err(Error::Integrity);
        }
        let (bytes,source)=validate_file(&self.proof.bytes,self.proof.manifest.size)?;
        if source!=self.snapshot.source || bytes!=self.snapshot.bytes
            || source!=self.proof.manifest.photo_source()? {return Err(Error::StageChanged);}
        self.proof.recheck_ready()?;
        // Physical IO is complete BEFORE entering the SQL writer. A deleted or
        // changed Source/publication never receives an immutable-byte exposure.
        let identity=self.identity.clone();let id=self.source_id;
        let observed=self.proof.owner.observation();let issuer=self.issuer.clone();
        tokio::runtime::Handle::current().block_on(self.proofs.with_transaction(move|scope| {
            issuer.check_in(scope.transaction(),&observed).map_err(|_|Error::TargetChanged)?;
            check_retained_source(scope.transaction(),&identity,id)
        })).map_err(|_|Error::Unknown)??;
        self.proof.recheck_ready()
    }
    pub fn manifest(&self)->&Manifest {self.proof.manifest()}
    pub fn path(&self)->&Path {self.identity.path()}
    pub fn snapshot(&self)->&PhotoSnapshot {&self.snapshot}
    #[allow(dead_code)] // Private handoff for the subsequent Host source consumer.
    pub(crate) fn owner_binding(&self)->&AccountStorageBinding {&self.proof.owner}
    #[allow(dead_code)] // Source-only checkpoint: no Host consumer is activated.
    pub(crate) fn source_id(&self)->i64 {self.source_id}
    #[allow(dead_code)] // Source-only checkpoint: no Host consumer is activated.
    pub(crate) fn identity(&self)->&StageIdentity {&self.identity}
}

/// Fully validate the actual bounded held inode, with independent EOF/fingerprint checks.
/// All filesystem checks precede immutable snapshot publication; Native later
/// validates these bytes/descriptor, never a post-transfer path observation.
pub(super) fn validate_file(file:&File,size:u64)->Result<(Box<[u8]>,GroupPhotoSource)> {
    if !(1..=1_048_576).contains(&size) {return Err(Error::TooLarge);}
    let before=Fingerprint::from(file.metadata()?);
    if before.size!=size || !before.staged() {return Err(Error::StageChanged);}
    let mut bytes=vec![0;size as usize];file.read_exact_at(&mut bytes,0)?;
    if file.read_at(&mut [0],size)?!=0 {return Err(Error::StageChanged);}
    let source=crate::group_photo_image::validate(&bytes).map_err(|_|Error::Integrity)?;
    if Fingerprint::from(file.metadata()?)!=before {return Err(Error::StageChanged);}
    Ok((bytes.into_boxed_slice(),source))
}
impl StagePublisher {
    pub(crate) async fn reacquire_photo_review(&self, original:&crate::runtime::AccountStorageObservation)->Result<AccountStorageBinding> {
        self.issuer.reacquire(original,&self.jobs.stopped()).await.map_err(|_|Error::TargetChanged)
    }

    /// Use the same actual copy/full-verification jobs and allocation serialization.
    /// Positive authority is produced from the live inode only, never persisted metadata.
    pub async fn verify_group_photo_ready(&self,binding:AccountStorageBinding,stage:String)->Result<VerifiedPhotoStage> {
        let publisher=self.clone();
        self.jobs.run(move|| {
            let _allocation=publisher.allocations.try_lock().map_err(|_|Error::Busy)?;
            publisher.protection.check(&binding)?;
            let proof=VerifiedStageBinding::verify_stage(&binding,&stage,1_048_576,None,Some(true),|_| {
                publisher.photo_live(&binding)
            })?;
            if !proof.manifest.is_group_photo() {return Err(Error::Integrity);}
            publisher.photo_live(&binding)?;
            Ok(VerifiedPhotoStage {proof})
        }).await.map_err(job_error)?
    }
    /// Consuming counted range read; the same proof returns only after actual IO
    /// finishes. Caller loss drops it in the actual worker, never during IO.
    pub async fn read_group_photo_range(&self,ready:VerifiedPhotoStage,offset:u64,length:usize)
        ->Result<(VerifiedPhotoStage,Vec<u8>)> {
        let publisher=self.clone();
        self.jobs.run(move|| {
            publisher.photo_live(&ready.proof.owner)?;
            let bytes=ready.read_range(offset,length)?;
            publisher.photo_live(&ready.proof.owner)?;
            Ok((ready,bytes))
        }).await.map_err(job_error)?
    }
    pub async fn claim_group_photo(&self,ready:VerifiedPhotoStage,intent:PhotoIntent)->Result<PhotoStageClaim> {
        let publisher=self.clone();
        self.jobs.run(move|| {
            let mut proof=ready.proof;
            publisher.photo_live(&proof.owner)?;proof.recheck_ready()?;
            if proof.manifest.phase!=Phase::Ready || !proof.manifest.is_group_photo() {return Err(Error::Integrity);}
            let mut next=proof.manifest.clone();next.phase=Phase::PhotoClaimed(intent);next.check()?;
            proof.publish_phase(next,|file,_|file.sync_all())?;
            // Lost sync/ownership creates no claim and never restores Ready.
            publisher.photo_live(&proof.owner)?;
            Ok(PhotoStageClaim {proof})
        }).await.map_err(job_error)?
    }
    /// Private Host-consumer handoff. No public activation or synthetic SendFile.
    /// The actual worker retains the claim through FULL completion, snapshot
    /// validation, local bookkeeping and caller loss. Uncertainty only adds denies.
    #[allow(dead_code)] // Called only by the next private Host consumer builder.
    pub(crate) async fn retain_photo_claim(&self,claim:PhotoStageClaim,sources:Arc<ManagedSources>)
        ->Result<RetainedPhotoSource> {
        let publisher=self.clone();
        self.jobs.run(move|| {
            let _allocation=publisher.allocations.try_lock().map_err(|_|Error::Busy)?;
            let mut proof=claim.proof;
            sources.stage_mutations().check_binding(&proof.owner)?;
            let stage=proof.manifest.stage_id.clone();
            // Reserve negative source protection BEFORE any transaction/uncertainty.
            let mut reservation=sources.reserve(proof.owner.observation(),stage.clone()).map_err(|_|Error::Busy)?;
            publisher.photo_live(&proof.owner)?;proof.recheck_ready()?;
            if !matches!(proof.manifest.phase,Phase::PhotoClaimed(_)) {return Err(Error::Integrity);}
            let identity=StageIdentity::capture(&proof)?;
            let (bytes,source)=validate_file(&proof.bytes,proof.manifest.size)?;
            proof.recheck_ready()?;
            if source!=proof.manifest.photo_source()? {return Err(Error::StageChanged);}
            let snapshot=PhotoSnapshot {bytes,source};
            let fingerprint=identity.to_persisted_json()?;
            let intent=serde_json::to_string(&identity.source_intent()?).map_err(|_|Error::Integrity)?;
            let observed=proof.owner.observation();let issuer=publisher.issuer.clone();let stopped=publisher.jobs.stopped();
            let original=identity.clone();
            let written=tokio::runtime::Handle::current().block_on(publisher.proofs.with_transaction(move|scope|->Result<i64> {
                let tx=scope.transaction();
                issuer.check_in(tx,&observed).map_err(|_|Error::TargetChanged)?;
                if stopped.is_cancelled() {return Err(Error::Cancelled);}
                let m=original.manifest();
                let publication=PublicationIdentity::from_source(&original)?;publication.require_unlinked_in(tx)?;
                super::publisher::check_indexed_veto(tx,&publication)?;
                let count:i64=tx.query_row("SELECT count(*) FROM (SELECT id FROM managed_source LIMIT 257)",[],|r|r.get(0)).map_err(|_|Error::Storage)?;
                if count>=256 {return Err(Error::Busy);}
                let conflict:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM managed_source WHERE stage_id=?1 OR client_id=?2 OR path=?3)
                    OR EXISTS(SELECT 1 FROM outbox WHERE client_id=?2)",rusqlite::params![m.stage_id,m.client_id,original.path().to_str()],|r|r.get(0)).map_err(|_|Error::Storage)?;
                if conflict {return Err(Error::Integrity);}
                let now=ch_db::now_millis();
                tx.execute("INSERT INTO managed_source(stage_id,client_id,account_id,plugin_id,account_created_at,
                    chat_id,topic_id,path,fingerprint_json,intent_json,created_at,updated_at)
                    VALUES(?1,?2,?3,?4,?5,?6,NULL,?7,?8,?9,?10,?10)",
                    rusqlite::params![m.stage_id,m.client_id,m.scope.account,m.scope.plugin,m.scope.account_created,
                        m.scope.chat,original.path().to_str(),fingerprint,intent,now]).map_err(|_|Error::Storage)?;
                let id=tx.last_insert_rowid();
                if tx.execute("UPDATE managed_stage_publication SET source_id=?1 WHERE stage_id=?2 AND source_id IS NULL",
                    rusqlite::params![id,m.stage_id]).map_err(|_|Error::Storage)?!=1 {return Err(Error::Integrity);}
                check_retained_source(tx,&original,id)?;
                issuer.check_in(tx,&observed).map_err(|_|Error::TargetChanged)?;
                if stopped.is_cancelled() {return Err(Error::Cancelled);}
                Ok(id)
            }));
            let source_id=match written {
                Ok(Ok(id))=>id,
                Ok(Err(error))=>{reservation.no_new_source();return Err(error);},
                Err(ManagedProofError::CommitUnknown(_)|ManagedProofError::RollbackUnknown(_)|ManagedProofError::TaskFailed)=>{
                    reservation.quarantine(Some(identity));return Err(Error::Unknown);
                },
                Err(error)=>{reservation.no_new_source();return Err(super::retirement::proof_error(error));},
            };
            // Even a later phase/fsync failure retains the known Source and charge.
            reservation.publish(source_id,identity.clone()).map_err(|_|Error::Unknown)?;
            let Phase::PhotoClaimed(intent)=&proof.manifest.phase else {return Err(Error::Integrity);};
            let mut next=proof.manifest.clone();next.phase=Phase::PhotoConsumed(intent.clone());
            proof.publish_phase(next,|file,_|file.sync_all()).map_err(|_|Error::Unknown)?;
            proof.recheck_ready().map_err(|_|Error::Unknown)?;
            publisher.photo_live(&proof.owner).map_err(|_|Error::Unknown)?;
            Ok(RetainedPhotoSource {proof,identity,snapshot,source_id,proofs:publisher.proofs.clone(),issuer:publisher.issuer.clone(),allocations:publisher.allocations.clone(),
                #[cfg(test)] transfer_checkpoint:publisher.source_checkpoint.clone()})
        }).await.map_err(job_error)?
    }
    fn photo_live(&self,owner:&AccountStorageBinding)->Result<()> {
        if self.jobs.stopped().is_cancelled() || !self.issuer.current(&owner.observation()) {return Err(Error::TargetChanged);}
        self.protection.check(owner)
    }
}
fn job_error(error:crate::managed_sources::Error)->Error {match error {
    crate::managed_sources::Error::Busy=>Error::Busy,crate::managed_sources::Error::Closed=>Error::Cancelled,
    crate::managed_sources::Error::Conflict=>Error::TargetChanged,_=>Error::Unknown,
}}

/// Metadata-only consistency check used by registration, capacity and negative
/// recovery. It grants no source read or authority from a database row.
pub(crate) fn check_retained_source(conn:&rusqlite::Connection,identity:&StageIdentity,id:i64)->Result<()> {
    let m=identity.manifest();
    if !m.is_group_photo() || !matches!(m.phase,Phase::PhotoClaimed(_)) || id<=0 {return Err(Error::Integrity);}
    let (fingerprint,intent):(Option<String>,Option<String>)=conn.query_row("SELECT
        CASE WHEN length(CAST(fingerprint_json AS BLOB))<=65536 THEN fingerprint_json END,
        CASE WHEN length(CAST(intent_json AS BLOB))<=65536 THEN intent_json END FROM managed_source
        WHERE id=?1 AND stage_id=?2 AND client_id=?3 AND account_id=?4 AND plugin_id=?5
        AND account_created_at=?6 AND chat_id=?7 AND topic_id IS NULL AND path=?8
        AND state='retained' AND settled_dispatch_id IS NULL",
        rusqlite::params![id,m.stage_id,m.client_id,m.scope.account,m.scope.plugin,m.scope.account_created,m.scope.chat,identity.path().to_str()],
        |r|Ok((r.get(0)?,r.get(1)?))).map_err(|_|Error::Integrity)?;
    if StageIdentity::from_persisted_json(&fingerprint.ok_or(Error::Integrity)?)?!=*identity {return Err(Error::Integrity);}
    identity.check_source_intent(&intent.ok_or(Error::Integrity)?)?;
    let publication:Option<String>=conn.query_row("SELECT CASE WHEN length(CAST(identity_json AS BLOB))<=65536
        THEN identity_json END FROM managed_stage_publication WHERE source_id=?1 AND stage_id=?2 AND client_id=?3
        AND account_id=?4 AND plugin_id=?5 AND account_created_at=?6 AND path=?7 AND version=1",
        rusqlite::params![id,m.stage_id,m.client_id,m.scope.account,m.scope.plugin,m.scope.account_created,identity.path().to_str()],
        |r|r.get(0)).map_err(|_|Error::Integrity)?;
    if PublicationIdentity::from_persisted_json(&publication.ok_or(Error::Integrity)?)?!=PublicationIdentity::from_source(identity)? {
        return Err(Error::Integrity);
    }
    let conflicting:bool=conn.query_row("SELECT EXISTS(SELECT 1 FROM managed_dispatch WHERE source_id=?1)
        OR EXISTS(SELECT 1 FROM managed_retirement WHERE source_id=?1)
        OR EXISTS(SELECT 1 FROM managed_source_retirement WHERE source_id=?1)
        OR EXISTS(SELECT 1 FROM managed_source_retained WHERE source_id=?1)
        OR EXISTS(SELECT 1 FROM managed_sent_receipt WHERE source_id=?1 OR stage_id=?2 OR client_id=?3 OR path=?4)
        OR EXISTS(SELECT 1 FROM managed_ready_retirement WHERE stage_id=?2 OR client_id=?3 OR path=?4)
        OR EXISTS(SELECT 1 FROM managed_ready_receipt WHERE stage_id=?2 OR client_id=?3 OR path=?4)
        OR EXISTS(SELECT 1 FROM managed_ready_retained WHERE stage_id=?2 OR client_id=?3 OR path=?4)
        OR EXISTS(SELECT 1 FROM outbox WHERE client_id=?3)",
        rusqlite::params![id,m.stage_id,m.client_id,identity.path().to_str()],|r|r.get(0)).map_err(|_|Error::Storage)?;
    if conflicting {return Err(Error::Integrity);}Ok(())
}

#[cfg(test)]
mod tests;
