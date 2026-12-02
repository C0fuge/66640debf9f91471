//! Actual owned phase metadata FD drops, never Source/native/byte closure.
use super::{Error,Result,VerifiedStageBinding,fd,manifest::{Manifest,Fingerprint,Phase},readers::{ReadCohort,ClosedReadCohort}};
use std::{fs::File,io::{Read,Seek,SeekFrom},os::unix::{fs::MetadataExt,ffi::OsStrExt}};

pub(super) struct PhaseMetadata {
    previous:File,before:Manifest,namespace:[fd::Identity;5],account:Vec<u8>,metadata:fd::Identity,fingerprint:Fingerprint,
    cohort:Option<ReadCohort>,
}
pub(super) struct OwnedPhaseClose {
    namespace:[fd::Identity;5],account:Vec<u8>,metadata:fd::Identity,before:Manifest,after:Manifest,
    cohort:Option<ReadCohort>,
}
impl PhaseMetadata {
    pub(super) fn capture(proof:&VerifiedStageBinding,previous:File,before:Manifest)->Result<Self> {
        proof.dir.bind(c"manifest.json",&previous)?;
        if proof.manifest()!=&before || (matches!(before.phase,Phase::Ready) && proof.owner.is_revoked()) {return Err(Error::StageChanged);}
        let metadata=previous.metadata()?;
        if !metadata.is_file() || metadata.mode()&0o7777!=0o600 || metadata.uid()!=fd::uid() || metadata.nlink()!=1 {
            return Err(Error::Integrity);
        }
        let fingerprint=Fingerprint::from(metadata);
        let mut namespace=proof.dir.ancestry_identity().into_iter().take(5).map(|(_,id)|id).collect::<Vec<_>>();
        if namespace.len()!=5 {return Err(Error::Integrity);}namespace.reverse();
        let account=proof.owner.observation().namespace().file_name().ok_or(Error::Integrity)?.as_bytes().to_vec();
        Ok(Self {metadata:fd::id(&previous)?,previous,before,account,namespace:namespace.try_into().map_err(|_|Error::Integrity)?,
            fingerprint,cohort:proof.phase_cohort()})
    }
    pub(super) fn check_original(&self,proof:&VerifiedStageBinding)->Result<()> {
        proof.dir.bind(c"manifest.json",&self.previous)?;
        if fd::id(&self.previous)?!=self.metadata || Fingerprint::from(self.previous.metadata()?)!=self.fingerprint {return Err(Error::StageChanged);}
        Ok(())
    }
    pub(super) fn close(self,proof:&VerifiedStageBinding,current:File,after:Manifest)->Result<OwnedPhaseClose> {
        proof.dir.bind(c"manifest.json",&current)?;proof.dir.check()?;
        let old=Fingerprint::from(self.previous.metadata()?);let new=current.metadata()?;
        if fd::id(&self.previous)?!=self.metadata || !old.same_unlinked_contents(&self.fingerprint)
            || !new.is_file() || new.uid()!=fd::uid() || new.nlink()!=1 || new.mode()&0o7777!=0o600
            || read(&self.previous)?!=self.before || read(&current)?!=after || (matches!(self.before.phase,Phase::Ready) && proof.owner.is_revoked())
        {return Err(Error::StageChanged);}
        let mut expected=self.before.clone();expected.phase=after.phase.clone();
        if expected!=after {return Err(Error::StageChanged);}
        let Self {previous,before,namespace,account,metadata,cohort,..}=self;
        // Both actual metadata opens close here. This does not yet close other
        // tracked readers; only a later genuine quiescence event can join it.
        drop(current);drop(previous);
        Ok(OwnedPhaseClose {namespace,account,metadata,before,after,cohort})
    }
}
fn read(file:&File)->Result<Manifest> {
    let size=file.metadata()?.len();if size>65536 {return Err(Error::Integrity);}
    let mut input=file;input.seek(SeekFrom::Start(0))?;let mut bytes=Vec::new();
    input.take(65537).read_to_end(&mut bytes)?;
    if bytes.len() as u64!=size {return Err(Error::StageChanged);}
    let manifest:Manifest=serde_json::from_slice(&bytes).map_err(|_|Error::Integrity)?;manifest.check()?;Ok(manifest)
}
impl OwnedPhaseClose {
    pub(super) fn is_group_photo(&self)->bool {self.before.is_group_photo()}
    pub(super) fn metadata(&self)->fd::Identity {self.metadata}
    pub(super) fn namespace(&self)->&[fd::Identity;5] {&self.namespace}
    pub(super) fn stage(&self)->&str {&self.before.stage_id}
    pub(super) fn account_folder(&self)->&[u8] {&self.account}
    pub(super) fn weight(&self)->Result<usize> {
        let before=serde_json::to_vec(&self.before).map_err(|_|Error::Integrity)?;
        let after=serde_json::to_vec(&self.after).map_err(|_|Error::Integrity)?;
        before.len().checked_add(after.len()).and_then(|n|n.checked_add(512)).ok_or(Error::Integrity)
    }
    pub(super) fn closed(&self)->Option<ClosedReadCohort> {self.cohort.as_ref()?.closed()}
}
