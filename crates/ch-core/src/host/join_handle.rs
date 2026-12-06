//! Public sealed ADR0070 consumer API. Pure DTOs never grant join authority.
use super::*;
use crate::host::{JoinOrigin,JoinReview,JoinOutcome,JoinAck,JoinWorkOwner,JoinedGroupObservation};
use crate::host::supervisor::join::{Input,Output,Call};
use std::time::{Instant,Duration};

impl HostHandle {
    /// Capture original account/storage/run/self/handshake metadata before any
    /// review await. The returned object holds no job, binding lease or FD.
    pub async fn capture_group_join_origin(&self,storage:crate::runtime::AccountStorageObservation)->Result<JoinOrigin,HostError> {
        let owner=storage.owner();
        self.invalidate_pinned_order_authority(&owner.plugin_id,&owner.account_id);
        self.invalidate_folder_rules_authority(&owner.plugin_id,&owner.account_id);
        self.0.registry.clear_admissions.invalidate(&owner.plugin_id,Some(&owner.account_id));
        self.0.registry.leave_admissions.invalidate(&owner.plugin_id,Some(&owner.account_id));
        let producer=self.source_producer(&owner.plugin_id,&owner.account_id).await?;
        match self.join_call(Input::Capture {producer,storage},CancellationToken::new(),None).await? {
            Output::Origin(origin)=>Ok(*origin),_=>Err(HostError::ShuttingDown),
        }
    }

    /// Exactly one tracked pure preview. Fix `deadline` at original App preview
    /// admission before awaits. `actual` is the consumer's genuine existing
    /// settings/account work owner, retained independently of the caller.
    pub async fn preview_group_join(&self,origin:&JoinOrigin,intent:ch_protocol::group_join::GroupPreviewJoinByLinkParams,cancel:CancellationToken,actual:JoinWorkOwner,deadline:Instant)->Result<JoinReview,HostError> {
        let deadline=deadline.min(Instant::now()+Duration::from_secs(60));
        match self.join_call(Input::preview(origin,intent,deadline),cancel,Some(actual)).await? {
            Output::Preview(value)=>Ok(*value),_=>Err(HostError::ShuttingDown),
        }
    }

    /// Consume the immutable original review once. Generic errors, caller loss,
    /// timeout and malformed frames never construct positive Refused evidence.
    /// The caller reserves its safe receipt/Open token before entering here.
    pub async fn join_original_group(&self,mut review:JoinReview,cancel:CancellationToken,actual:JoinWorkOwner,deadline:Instant)->Result<JoinOutcome,HostError> {
        review.deadline=review.expires_at().min(deadline).min(Instant::now()+Duration::from_secs(60));
        match self.join_call(Input::Join(review),cancel,Some(actual)).await? {
            Output::Join(value)=>Ok(*value),_=>Err(HostError::ShuttingDown),
        }
    }

    /// One canonical targeted chats.get after genuine strict final success.
    /// Caller holds original account lane, then acquires the exact real whole
    /// thread guard. The SAME guard and actual owner travel into the writer.
    pub async fn read_joined_group(&self,mut ack:JoinAck,cancel:CancellationToken,thread_guard:JoinWorkOwner)->Result<JoinedGroupObservation,HostError> {
        let actual=ack.actual.clone();ack.thread=Some(thread_guard);
        match self.join_call(Input::Get(ack),cancel,Some(actual)).await? {
            Output::Get(value)=>Ok(*value),_=>Err(HostError::ShuttingDown),
        }
    }

    async fn join_call(&self,input:Input,cancel:CancellationToken,actual:Option<JoinWorkOwner>)->Result<Output,HostError> {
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
        command.send(Command::Join(Box::new(Call {input,cancel,actual,reply}))).await.map_err(|_|HostError::ShuttingDown)?;
        let result=receive.await.map_err(|_|HostError::ShuttingDown)?;caller.0=None;result
    }
}
