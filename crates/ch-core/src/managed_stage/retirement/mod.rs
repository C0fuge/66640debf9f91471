//! Actual owned Ready disposal. Metadata and phase labels never manufacture Closed.
pub(super) mod files;
mod journal;
pub(super) mod consumers;
use super::{Error,Result,StagePublisher,PublicationIdentity,VerifiedStageBinding,manifest::{Manifest,Phase},catalog::PrivateByteCatalog};
use crate::runtime::{AccountStorageBinding,ManagedProofError};
use std::{path::Path,sync::Arc};

/// Logical history never permits clearing a current selection or its charge.
pub enum ReadyDiscard { Fresh(ClosedReadySelection), Historical, Retained }
/// Produced only by this actual consuming retirement after known FULL completion.
/// Contains metadata only, with neither Clone/serde nor a public constructor.
pub struct ClosedReadySelection {state:Box<ClosedSelectionState>}
struct ClosedSelectionState {catalog:Arc<PrivateByteCatalog>,manifest:Manifest,path:std::path::PathBuf,
    original:crate::runtime::AccountStorageObservation}
impl ClosedReadySelection {
    pub fn validate_original(self,owner:&AccountStorageBinding,manifest:&Manifest,path:&Path)->Result<()> {
        if !Arc::ptr_eq(&self.state.catalog,&owner.stage_mutations()?.catalog)
            || owner.observation()!=self.state.original
            || self.state.manifest!=*manifest || self.state.path!=path
            || owner.owner().account_id!=manifest.scope.account
            || owner.owner().plugin_id!=manifest.scope.plugin || owner.owner().created_at!=manifest.scope.account_created
        {return Err(Error::TargetChanged);}
        Ok(())
    }
}
pub(super) fn proof_error(error:ManagedProofError)->Error {match error {
    ManagedProofError::Busy=>Error::Busy,ManagedProofError::Closed=>Error::Cancelled,
    ManagedProofError::DurabilityUnavailable|ManagedProofError::Database(_)|ManagedProofError::ActiveTransaction=>Error::Storage,
    _=>Error::Unknown,
}}
impl StagePublisher {
    /// No new operation/RPC or Source route. The actual counted worker retains
    /// original owner, kernel, writer, flock and FDs even when its waiter is lost.
    pub async fn discard_ready(&self,owner:&AccountStorageBinding,manifest:Manifest)->Result<ReadyDiscard> {
        manifest.check()?;
        if manifest.phase!=Phase::Ready || !self.issuer.current(&owner.observation()) {return Err(Error::TargetChanged);}
        self.protection.check(owner)?;
        let owner=owner.retain_binding();let publisher=self.clone();
        self.jobs.run_scoped(move|work|publisher.discard_owned(owner,manifest,&work)).await.map_err(|e|match e {
            crate::managed_sources::Error::Busy=>Error::Busy,crate::managed_sources::Error::Closed=>Error::Cancelled,_=>Error::Unknown,
        })?
    }
    fn discard_owned(&self,owner:AccountStorageBinding,manifest:Manifest,
        work:&crate::managed_sources::BlockingWork<'_>)->Result<ReadyDiscard> {
        let writer=self.proofs.reserve_exclusive(&self.jobs,work).map_err(proof_error)?;
        let path=owner.observation().namespace().join("uploads").join(&manifest.stage_id).join("bytes");
        // Logical replay precedes any stage descriptor/catalog/quota inspection.
        if let Some(history)=writer.with_transaction(|scope|journal::history(scope.transaction(),&self.issuer,&owner,&manifest,&path))
            .map_err(proof_error)?? {
            if matches!(history,ReadyDiscard::Retained) {self.protection.retain_unknown(&owner,&manifest.stage_id);}
            return Ok(history);
        }
        let catalog=owner.stage_mutations()?.catalog.clone();
        let excluded=catalog.exclude_bound(&writer)?;
        let live=|phase:&str|->Result<()> {
            if self.jobs.stopped().is_cancelled() {return Err(Error::Cancelled);}
            if !self.issuer.current(&owner.observation()) {return Err(Error::TargetChanged);}
            self.protection.check(&owner)?;
            drop(catalog.read_excluded(&excluded)?);
            self.retirement_at(phase)
        };
        live("excluded")?;
        let proof=VerifiedStageBinding::verify_ready_excluded(&owner,&manifest.stage_id,&excluded,|_|live("verify"))?;
        if proof.manifest()!=&manifest {return Err(Error::StageChanged);}
        let identity=PublicationIdentity::capture(&owner,&proof.dir,proof.manifest())?;
        let coverage=writer.with_transaction(|scope|->Result<_> {
            super::publisher::check_unadmitted(scope.transaction(),&self.issuer,&owner.observation(),&self.jobs.stopped(),&identity,true)?;
            ch_db::managed_reference_coverage(scope.transaction()).map_err(|_|Error::Storage)
        }).map_err(proof_error)??;
        let coverage=if !coverage.complete || coverage.dirty {writer.backfill_step().map_err(proof_error)?.coverage} else {coverage};
        if !coverage.complete || coverage.dirty || coverage.blocked {return Err(Error::Busy);}
        live("coverage_checked")?;
        consumers::check(&writer)?;
        live("consumers_checked")?;
        self.check_aliases_excluded(&writer,owner.retain_binding(),identity.clone(),&excluded)?;
        live("aliases_checked")?;
        catalog.refresh_excluded(&excluded)?;
        live("catalog_refreshed")?;
        let files=files::Files::open(proof)?;
        live("files_open")?;
        let ticket=catalog.prepare_discard(files.proof(),files.metadata())?;
        live("before_intent")?;
        let nonce=crate::host::managed_nonce().ok_or(Error::Storage)?;
        let journal=writer.with_transaction(|scope|journal::Journal::intent(scope.transaction(),&self.issuer,&owner,&self.jobs.stopped(),identity,nonce))
            .map_err(proof_error)??;
        // Every physical step is consuming. On any error its actual original
        // descriptors drop before the negative handoff below. Never resume FS.
        let physical:Result<files::ClosedReadyOutcome>=(|| {
            live("intent")?;
            let files=files.mark(live)?;
            journal.advance(&writer,"intent","marked")?;
            live("marked_commit")?;
            let files=files.unlink_bytes(live)?;
            journal.advance(&writer,"marked","bytes_absent")?;
            live("bytes_commit")?;
            let files=files.remove(live)?;
            let closed=files.close(live)?;
            closed.check_absent()?;
            journal.advance(&writer,"bytes_absent","stage_absent")?;
            live("stage_commit")?;closed.check_absent()?;
            journal.compact(&writer,&closed)?;
            Ok(closed)
        })();
        match physical {
            Ok(closed)=>{
                // The only catalog settlement input is the opaque actual close
                // outcome, after independently known compact FULL completion.
                let settlement:Result<()>=(|| {
                    live("before_settle")?;closed.check_absent()?;
                    ticket.settle(&closed)?;
                    drop(closed);
                    catalog.refresh_excluded(&excluded)?;Ok(())
                })();
                // Known physical/logical history is not a current App charge
                // receipt if exact live settlement failed. Never downgrade this
                // to a retryable Busy/Integrity that could silently free quota.
                if settlement.is_err() {return Err(Error::Unknown);}
                Ok(ReadyDiscard::Fresh(ClosedReadySelection {state:Box::new(ClosedSelectionState {
                    catalog,manifest,path,original:owner.observation(),
                })}))
            }
            Err(_)=>{
                // Known-negative bookkeeping, never a fake closure or Source
                // release. It may conservatively stop generic file inputs.
                self.protection.retain_unknown(&owner,&manifest.stage_id);
                journal.retain(&writer)?;
                drop(ticket);
                Ok(ReadyDiscard::Retained)
            }
        }
    }
    fn retirement_at(&self,_phase:&str)->Result<()> {
        #[cfg(test)]
        {
            let callback=self.retirement_checkpoint.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
            if let Some(callback)=callback {return callback(_phase);}
        }
        Ok(())
    }
    #[cfg(test)]
    pub(crate) fn retirement_checkpoint_for_test(&self,callback:super::publisher::RetirementCheckpoint) {
        *self.retirement_checkpoint.lock().unwrap_or_else(std::sync::PoisonError::into_inner)=Some(callback);
    }
}
