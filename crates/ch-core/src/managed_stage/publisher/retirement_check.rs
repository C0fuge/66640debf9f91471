//! Point-in-time negative inspection only. No retirement/reader-closure grant.
use super::{StagePublisher,Error,Result,check_unadmitted,check_indexed_veto};
use crate::{managed_stage::{PublicationIdentity,VerifiedStageBinding,manifest::hex},runtime::AccountStorageBinding};

impl StagePublisher {
    /// Veto a Ready discard while an actual counted reader is already alive.
    /// The real bounded worker excludes new local readers, re-verifies original
    /// Ready bytes/namespace and probes current indexed references. All its real
    /// guards/FDs close before returning. Success is a point observation only;
    /// physical retirement must independently reacquire and retain the guards
    /// through durable intent, actual unlink/FD closure and exact settlement.
    /// This never writes a retirement phase, deletes, dispatches or frees quota.
    pub async fn check_retirement_window(&self,owner:&AccountStorageBinding,stage:String)->Result<()> {
        if !hex(&stage,32) || !self.issuer.current(&owner.observation()) {return Err(Error::TargetChanged);}
        self.protection.check(owner)?;
        let owner=owner.retain_binding();
        let publisher=self.clone();
        self.jobs.run_scoped(move|work| {
            let writer=publisher.proofs.reserve_exclusive(&publisher.jobs,&work).map_err(super::aliases::proof_error)?;
            if publisher.jobs.stopped().is_cancelled() || !publisher.issuer.current(&owner.observation()) {
                return Err(Error::TargetChanged);
            }
            publisher.protection.check(&owner)?;
            let catalog=owner.stage_mutations()?.catalog.clone();
            // Try only: a chooser or this Core's existing proof may be unclosable.
            // The genuine bound kernel owner is mandatory, even for no readers.
            let excluded=catalog.exclude_bound(&writer)?;
            let proof=VerifiedStageBinding::verify_ready_excluded(&owner,&stage,&excluded,|_| {
                if publisher.jobs.stopped().is_cancelled() {return Err(Error::Cancelled);}
                if !publisher.issuer.current(&owner.observation()) {return Err(Error::TargetChanged);}
                Ok(())
            })?;
            let identity=PublicationIdentity::capture(&owner,&proof.dir,proof.manifest())?;
            let observed=owner.observation();
            writer.with_transaction(|scope|->Result<()> {
                check_unadmitted(scope.transaction(),&publisher.issuer,&observed,&publisher.jobs.stopped(),&identity,true)?;
                check_indexed_veto(scope.transaction(),&identity)
            }).map_err(super::aliases::proof_error)??;
            publisher.check_aliases_excluded(&writer,owner,identity,&excluded)?;
            proof.recheck_ready()?;
            if publisher.jobs.stopped().is_cancelled() {return Err(Error::Cancelled);}
            // proof/alias FDs close before excluded, then writer/slot. Returning
            // this unit result never extends that real exclusion window.
            Ok(())
        }).await.map_err(|error|match error {
            crate::managed_sources::Error::Closed=>Error::Cancelled,
            crate::managed_sources::Error::Busy=>Error::Busy,
            _=>Error::Unknown,
        })?
    }
}
