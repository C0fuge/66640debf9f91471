//! Public sealed consumer API; no creation authority is accepted from DTOs.
use super::*;
use crate::host::{CreationCandidate,CreationOrigin,CreationReview,CreationOutcome,CreationAck,CreationWorkOwner,NewGroupObservation};
use crate::host::supervisor::creation::{Input,Output,Call};
use std::time::{Instant,Duration};

impl HostHandle {
    /// Capture the original account before chooser/review awaits. This retains
    /// no storage lease, FD, job slot or settings/thread lock.
    pub async fn capture_group_creation_origin(&self,storage:crate::runtime::AccountStorageObservation)->Result<CreationOrigin,HostError> {
        let owner=storage.owner();
        self.invalidate_pinned_order_authority(&owner.plugin_id,&owner.account_id);
        self.invalidate_folder_rules_authority(&owner.plugin_id,&owner.account_id);
        self.0.registry.clear_admissions.invalidate(&owner.plugin_id,Some(&owner.account_id));
        self.0.registry.leave_admissions.invalidate(&owner.plugin_id,Some(&owner.account_id));
        let producer=self.source_producer(&owner.plugin_id,&owner.account_id).await?;
        match self.creation_call(Input::Capture {producer,storage},CancellationToken::new(),None).await? {
            Output::Origin(origin)=>Ok(*origin),_=>Err(HostError::ShuttingDown),
        }
    }

    /// Original bounded choice read; `deadline` is fixed BEFORE consumer awaits.
    /// The Host validates the complete bounded list and exports only safe
    /// candidates. The future App issues its one-use choice context; this
    /// projection grants no creation authority.
    pub async fn read_group_creation_choices(&self,origin:&CreationOrigin,cancel:CancellationToken,actual:CreationWorkOwner,deadline:Instant)->Result<Vec<CreationCandidate>,HostError> {
        let deadline=deadline.min(Instant::now()+Duration::from_secs(60));
        match self.creation_call(Input::choices(origin,deadline),cancel,Some(actual)).await? {
            Output::Choices(value)=>Ok(value),_=>Err(HostError::ShuttingDown),
        }
    }

    /// Genuine original preview with exact echo validation. Consumer choice
    /// lifetime and ledger invalidation remain the future App's obligations.
    pub async fn preview_group_creation(&self,origin:&CreationOrigin,intent:ch_protocol::group_create::GroupPreviewCreateParams,cancel:CancellationToken,actual:CreationWorkOwner,deadline:Instant)->Result<CreationReview,HostError> {
        let deadline=deadline.min(Instant::now()+Duration::from_secs(60));
        match self.creation_call(Input::preview(origin,intent,deadline),cancel,Some(actual)).await? {
            Output::Preview(value)=>Ok(*value),_=>Err(HostError::ShuttingDown),
        }
    }

    /// Consume the original settled preview exactly once. Generic errors and
    /// lost callers remain unknown; only Refused carries private correlation.
    pub async fn create_original_group(&self,mut review:CreationReview,cancel:CancellationToken,actual:CreationWorkOwner,deadline:Instant)->Result<CreationOutcome,HostError> {
        review.deadline=review.expires_at().min(deadline).min(Instant::now()+Duration::from_secs(60));
        match self.creation_call(Input::Create(review),cancel,Some(actual)).await? {
            Output::Create(value)=>Ok(*value),_=>Err(HostError::ShuttingDown),
        }
    }

    /// Exactly one targeted ordinary read under the SAME actual original work.
    /// Acquire the real new whole-thread guard after holding the account lane
    /// and before this read; retain it through conditional ingestion and open.
    pub async fn read_created_group(&self,mut ack:CreationAck,cancel:CancellationToken,new_thread_guard:CreationWorkOwner)->Result<NewGroupObservation,HostError> {
        let actual=ack.actual.clone();
        ack.thread=Some(new_thread_guard);
        match self.creation_call(Input::Get(ack),cancel,Some(actual)).await? {
            Output::Get(value)=>Ok(*value),_=>Err(HostError::ShuttingDown),
        }
    }

    async fn creation_call(&self,input:Input,cancel:CancellationToken,actual:Option<CreationWorkOwner>)->Result<Output,HostError> {
        self.invalidate_pinned_order_authority(input.plugin(),input.account());
        self.invalidate_folder_rules_authority(input.plugin(),input.account());
        self.0.registry.clear_admissions.invalidate(input.plugin(),Some(input.account()));
        self.0.registry.leave_admissions.invalidate(input.plugin(),Some(input.account()));
        let plugin=input.plugin().to_owned();
        let command=self.supervisor(&plugin)?.ok_or(HostError::ShuttingDown)?;
        struct Caller(Option<CancellationToken>);
        impl Drop for Caller {fn drop(&mut self) {if let Some(token)=self.0.take() {token.cancel();}}}
        let cancel=cancel.child_token();let mut caller=Caller(Some(cancel.clone()));
        let (reply,receive)=oneshot::channel();
        command.send(Command::Creation(Box::new(Call {input,cancel,actual,reply}))).await.map_err(|_|HostError::ShuttingDown)?;
        let result=receive.await.map_err(|_|HostError::ShuttingDown)?;
        caller.0=None;
        result
    }
}
