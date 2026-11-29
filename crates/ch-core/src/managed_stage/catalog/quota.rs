//! Fresh negative allocation observations, never reader/absence/cleanup grants.
use super::*;
use crate::managed_stage::{fd,manifest::{Manifest,Fingerprint}};
use std::os::unix::ffi::OsStrExt;
pub(in crate::managed_stage) struct PhysicalCharge {
    pub namespace:[fd::Identity;5],pub path:PathBuf,pub manifest:Manifest,pub fingerprint:Fingerprint,
}
pub(in crate::managed_stage) struct Snapshot {pub charges:Vec<PhysicalCharge>,epoch:u64}
impl PrivateByteCatalog {
    pub(in crate::managed_stage) fn quota_snapshot(&self)->Result<Snapshot> {
        // First actual scan retains every newly discovered negative. A second
        // independent walk must still represent that original history. No FS
        // runs while holding the catalog mutex; the caller holds its real scope.
        let view=self.refresh().map_err(|error|match error {
            Error::Cancelled|Error::TargetChanged=>error,_=>Error::Busy,
        })?;
        #[cfg(not(test))]
        let scanned=super::scan::walk(&self.data_dir);
        #[cfg(test)]
        let scanned=super::scan::walk_with_probe(&self.data_dir,None);
        let state=self.lock();
        if !scanned.complete || scanned.charges.len()!=scanned.stages.len() || state.closed || state.poisoned || state.phases.any_pending()
            || state.active!=0 || state.epoch!=view.epoch() || !state.complete || state.root!=scanned.root
        {return Err(Error::Busy);}
        for (key,old) in &state.stages {
            let current=scanned.stages.get(key).ok_or(Error::Busy)?;
            if old.kind==StageKind::Unknown || old.directory!=current.directory || old.scope!=current.scope || old.client!=current.client
            {return Err(Error::Busy);}
        }
        if state.stages.len()!=scanned.stages.len() {return Err(Error::Busy);}
        // Every currently named inode must have been independently recorded by
        // the first walk too. A concurrent change refuses rather than being lost.
        for (inode,current) in &scanned.origins {
            if state.origins.get(inode)!=Some(current) || matches!(current,origins::Observation::Ambiguous) {return Err(Error::Busy);}
        }
        for inode in &state.inodes {
            let old=state.origins.get(inode).ok_or(Error::Busy)?;
            if scanned.origins.get(inode)==Some(old) && !matches!(old,origins::Observation::Ambiguous) {continue;}
            // Ordinary phase publication replaced a manifest inode. Preserve its
            // negative; the same original named stage still covers its slot.
            let origins::Observation::At(location)=old else {return Err(Error::Busy);};
            if location.name!=b"manifest.json" || !scanned.charges.iter().any(|charge|
                charge.namespace==location.namespace && charge.manifest.stage_id.as_bytes()==location.key.stage.as_slice()
                && charge.path.parent().and_then(|p|p.parent()).and_then(|p|p.parent()).and_then(|p|p.file_name())
                    .is_some_and(|name|name.as_bytes()==location.key.account.as_slice()))
            {return Err(Error::Busy);}
        }
        Ok(Snapshot {charges:scanned.charges,epoch:view.epoch()})
    }
    pub(in crate::managed_stage) fn check_quota_epoch(&self,snapshot:&Snapshot)->Result<()> {
        let state=self.lock();
        if state.closed || state.poisoned || !state.complete || state.active!=0 || state.epoch!=snapshot.epoch {return Err(Error::Busy);}
        Ok(())
    }
}
