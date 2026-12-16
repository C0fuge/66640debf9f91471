//! Actual original native Source, FULL intent, consuming FD close and settlement.
pub(crate) mod files;
mod refs;
mod journal;
use super::{Error,Result,StagePublisher,VerifiedStageBinding,manifest::Phase};
use crate::{managed_sources::NativeRetirement,runtime::{ExclusiveProof,AccountStorageBinding,ChangeBus},ingest::{Applied,Change}};
use super::retirement::proof_error;

impl StagePublisher {
    pub(crate) async fn retire_source(&self,original:NativeRetirement,bus:ChangeBus) {
        // Reacquire only the ORIGINAL Accounts observation, before queuing any
        // FS closure; a newly minted Gate cannot adopt an older native result.
        let binding=match self.issuer.reacquire(original.owner(),&self.jobs.stopped()).await {
            Ok(binding)=>binding,Err(_)=>return,
        };
        let revoked=binding.revocation();let publisher=self.clone();
        // One bounded async scheduler may wait for a real counted slot. Its
        // cancellation loses cleanup permission and never releases a Source.
        let jobs=self.jobs.clone();
        let _=jobs.run_scoped_wait_until(&revoked,move|work|publisher.retire_source_owned(original,binding,bus,&work)).await;
    }
    fn retire_source_owned(&self,mut original:NativeRetirement,owner:AccountStorageBinding,bus:ChangeBus,
        work:&crate::managed_sources::BlockingWork<'_>)->Result<()> {
        let mut temporary=true;let mut retry_revision=None;
        let result:Result<files::ClosedSourceOutcome>=(|| {
            let writer=self.proofs.reserve_exclusive(&self.jobs,work).map_err(proof_error)?;
            let catalog=owner.stage_mutations()?.catalog.clone();let excluded=catalog.exclude_bound(&writer)?;
            let live=|phase:&str|->Result<()> {
                if self.jobs.stopped().is_cancelled() || !original.current() || !self.issuer.current(&owner.observation()) {
                    return Err(Error::TargetChanged);
                }
                self.protection.check(&owner)?;drop(catalog.read_excluded(&excluded)?);
                self.source_at(phase)?;
                if self.jobs.stopped().is_cancelled() || !original.current() || !self.issuer.current(&owner.observation()) {
                    return Err(Error::TargetChanged);
                }
                self.protection.check(&owner)?;drop(catalog.read_excluded(&excluded)?);Ok(())
            };
            live("excluded")?;
            // This is only an earlier metadata veto, not a physical proof.
            let revision=writer.with_transaction(|scope|->Result<i64> {
                refs::check(scope.transaction(),&original)?;
                scope.transaction().query_row("SELECT revision FROM managed_ref_clock WHERE singleton=1",[],|r|r.get(0)).map_err(|_|Error::Storage)
            }).map_err(proof_error)??;
            if revision<0 {return Err(Error::Busy);}retry_revision=Some(revision);
            let proof=VerifiedStageBinding::verify_source_excluded(&owner,original.identity(),&excluded,|_|live("verify"))?;
            let coverage=writer.with_transaction(|scope|ch_db::managed_reference_coverage(scope.transaction()))
                .map_err(proof_error)?.map_err(|_|Error::Storage)?;
            let coverage=if !coverage.complete || coverage.dirty {writer.backfill_step().map_err(proof_error)?.coverage} else {coverage};
            if !coverage.complete || coverage.dirty || coverage.blocked {return Err(Error::Busy);}
            super::retirement::consumers::check(&writer)?;live("consumers_checked")?;
            let revision=refs::aliases(&writer,&original,&proof,&mut retry_revision,live)?;
            catalog.refresh_excluded(&excluded)?;live("catalog_refreshed")?;
            let files=files::Files::open(proof,&original)?;
            let ticket=catalog.prepare_source(files.proof(),files.metadata())?;
            live("before_intent")?;
            let nonce=crate::host::managed_nonce().ok_or(Error::Storage)?;
            let journal=match writer.with_transaction(|scope|journal::Journal::intent(scope.transaction(),&original,revision,nonce)) {
                Ok(Ok(journal))=>{temporary=false;journal},
                Ok(Err(error))=>return Err(error), // actual known rollback; still before physical mutation
                Err(error)=>{temporary=false;self.proofs.failure_signal().cancel();return Err(proof_error(error));},
            };
            // This one-way negative marker only prevents later deferral. The
            // actual FULL result above, original native observation and real
            // live guards remain necessary for every physical step.
            // Borrowing original in `live` keeps the original metadata lifetime.
            let native=original.native().map_err(|_|Error::Integrity)?;
            if matches!(native.evidence(), Some(crate::outbox::RetirementEvidence::History(_))) {
                let m = original.identity().manifest();
                bus.publish_local("managed_source", Applied { account_id: m.scope.account.clone(),
                    event: "local.managed_source_detached".into(), changes: vec![Change::MessagesUpserted {
                        chat_id: m.scope.chat.clone(), created: vec![], updated: vec![native.message().to_owned()],
                    }], ..Default::default() });
            }
            let physical:Result<files::ClosedSourceOutcome>=(|| {
                live("intent")?;
                let files=files.mark(&journal,live)?;journal.advance(&writer,"intent","marked")?;live("marked_commit")?;
                let files=files.unlink_bytes(live)?;journal.advance(&writer,"marked","bytes_absent")?;live("bytes_commit")?;
                let files=files.remove(live)?;let closed=files.close(live)?;closed.check_absent()?;
                journal.advance(&writer,"bytes_absent","stage_absent")?;live("stage_commit")?;closed.check_absent()?;Ok(closed)
            })();
            let settlement:Result<files::ClosedSourceOutcome>=(|| {
                let closed=physical?;
                // Actual catalog settlement and fresh genuine scan precede
                // final FULL Source/birth/attempt compaction.
                live("before_settle")?;closed.check_absent()?;ticket.settle_source(&closed)?;
                catalog.refresh_excluded(&excluded)?;live("catalog_settled")?;closed.check_absent()?;
                journal.compact(&writer,&original,&closed)?;live("compacted")?;
                Ok(closed)
            })();
            if settlement.is_err() {
                // Every physical owner/outcome was consumed or dropped first.
                // Even a failed negative handoff cannot leave pending fences
                // silently active: the real control watcher stops ingress/Host.
                self.protection.retain_unknown(&owner,&original.identity().manifest().stage_id);
                let retained=journal.retain(&writer);
                self.proofs.failure_signal().cancel();
                retained?;return Err(Error::Unknown);
            }
            settlement
        })();
        // Only a pre-intent Busy / actual known rollback can restore the SAME
        // in-process observation. Unknown commit, lost worker or real FS work
        // leaves its original negative charged and can never be retried here.
        #[cfg(test)]
        if let Err(error)=&result {eprintln!("Source retirement stopped: {error:?}; pre-intent={temporary}");}
        if !temporary {original.intent_started();}
        match result {
            Ok(closed)=>{
                if original.settle(&closed).is_err() {self.proofs.failure_signal().cancel();return Err(Error::Unknown);}
                drop(closed);Ok(())
            },
            Err(error)=>{
                if error==Error::Busy && temporary {let _=original.defer(retry_revision);}
                Err(error)
            },
        }
    }
    fn source_at(&self,_phase:&str)->Result<()> {
        #[cfg(test)]
        if let Some(checkpoint)=self.source_checkpoint.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone() {return checkpoint(_phase);}
        Ok(())
    }
    #[cfg(test)]
    pub(crate) fn source_checkpoint_for_test(&self,checkpoint:super::publisher::RetirementCheckpoint) {
        *self.source_checkpoint.lock().unwrap_or_else(std::sync::PoisonError::into_inner)=Some(checkpoint);
    }
}
