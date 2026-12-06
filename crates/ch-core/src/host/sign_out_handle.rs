//! ADR0077 sealed consumer seam. Account suspension is issued only by Accounts.
use super::*;
use crate::host::supervisor::sign_out::{Call, Input, Output};
use crate::host::{
    SignOutAck, SignOutOrigin, SignOutRead, SignOutReview, SignOutUpdate, SignOutWorkOwner,
};
use std::time::{Duration, Instant};
impl HostHandle {
    /// Capture the original current run before any await. The returned metadata
    /// owns no storage binding, worker, secret values or live network operation.
    pub async fn capture_account_sign_out_origin(
        &self,
        storage: crate::runtime::AccountStorageObservation,
    ) -> Result<SignOutOrigin, HostError> {
        let admitted_deadline = Instant::now() + Duration::from_secs(60);
        let owner = storage.owner();
        self.check_original_account_admission(&owner.plugin_id, Some(&owner.account_id))?;
        self.invalidate_folder_rules_siblings(&owner.plugin_id, &owner.account_id);
        self.0
            .registry
            .folder_rules_admissions
            .invalidate(&owner.plugin_id, Some(&owner.account_id));
        let producer = self
            .source_producer(&owner.plugin_id, &owner.account_id)
            .await?;
        match self
            .sign_out_call(
                Input::Capture {
                    producer,
                    storage: Box::new(storage),
                    admitted_deadline,
                },
                CancellationToken::new(),
                None,
            )
            .await?
        {
            Output::Origin(origin) => Ok(*origin),
            _ => Err(HostError::ShuttingDown),
        }
    }
    /// Read with the SAME original App four-job allocation. into_review drops
    /// the work allocation and leaves only the original one-use human review.
    pub async fn read_original_account_sign_out(
        &self,
        origin: &SignOutOrigin,
        cancel: CancellationToken,
        actual: SignOutWorkOwner,
        app_deadline: Instant,
    ) -> Result<SignOutRead, HostError> {
        let deadline = app_deadline
            .min(origin.admitted_deadline())
            .min(Instant::now() + Duration::from_secs(60));
        self.0
            .registry
            .sign_out_lanes
            .check_scope(origin.plugin(), Some(origin.account_id()))?;
        self.invalidate_folder_rules_siblings(origin.plugin(), origin.account_id());
        self.0
            .registry
            .folder_rules_admissions
            .invalidate(origin.plugin(), Some(origin.account_id()));
        let admission = self
            .0
            .registry
            .sign_out_admissions
            .revoke(origin.plugin(), Some(origin.account_id()));
        let actual = origin
            .storage()
            .retain_original_work(actual)
            .map_err(|_| HostError::ShuttingDown)?;
        match self
            .sign_out_call(
                Input::read(origin, deadline, admission),
                cancel,
                Some(actual),
            )
            .await?
        {
            Output::Read(read) => Ok(*read),
            _ => Err(HostError::ShuttingDown),
        }
    }
    /// Consume an original displayed review locally. No account/tuple/policy
    /// supplied by a renderer can construct this immutable update.
    pub fn review_original_account_sign_out(
        &self,
        mut review: SignOutReview,
    ) -> Result<SignOutUpdate, HostError> {
        if !review.can_sign_out() {
            return Err(HostError::code(
                ch_protocol::ErrorCode::Unavailable,
                "original sign-out unavailable",
            ));
        }
        review.admission = self.0.registry.sign_out_admissions.consume(
            review.origin().plugin(),
            review.origin().account_id(),
            &review.admission,
        )?;
        self.invalidate_folder_rules_siblings(
            review.origin().plugin(),
            review.origin().account_id(),
        );
        self.0
            .registry
            .folder_rules_admissions
            .invalidate(review.origin().plugin(), Some(review.origin().account_id()));
        SignOutUpdate::prepare(review)
    }
    /// Accounts must first durably suspend this exact enabled run using the SAME
    /// allocation. This consumes both authorities; possible dispatch errors mean
    /// stable uncertainty, never permission to retry against later account state.
    pub async fn sign_out_original_account(
        &self,
        update: SignOutUpdate,
        continuation: crate::runtime::AccountSignOutContinuation,
        cancel: CancellationToken,
        actual: SignOutWorkOwner,
    ) -> Result<SignOutAck, HostError> {
        if !update.suspended_current()
            || !continuation.matches(update.origin().storage())
            || !continuation.retains(&actual)
        {
            return Err(HostError::code(
                ch_protocol::ErrorCode::Unavailable,
                "original sign-out unavailable",
            ));
        }
        let admission = self.0.registry.sign_out_admissions.consume(
            update.origin().plugin(),
            update.origin().account_id(),
            update.admission(),
        )?;
        let continuation = Arc::new(continuation);
        match self
            .sign_out_call(
                Input::Final {
                    update: Box::new(update),
                    admission,
                    continuation,
                },
                cancel,
                Some(actual),
            )
            .await?
        {
            Output::Final(ack) => Ok(*ack),
            _ => Err(HostError::ShuttingDown),
        }
    }
    /// External account actions revoke detached original review authority before
    /// validation. Pending original lifecycle work remains owned until settlement.
    pub fn invalidate_account_sign_out_authority(&self, plugin: &str, account: &str) {
        self.0
            .registry
            .sign_out_admissions
            .invalidate(plugin, Some(account));
        let _ = self
            .0
            .registry
            .sign_out_lanes
            .check_scope(plugin, Some(account));
    }
    async fn sign_out_call(
        &self,
        input: Input,
        cancel: CancellationToken,
        actual: Option<SignOutWorkOwner>,
    ) -> Result<Output, HostError> {
        let plugin = input.plugin().to_owned();
        let command = self.supervisor(&plugin)?.ok_or(HostError::ShuttingDown)?;
        struct Caller(Option<CancellationToken>);
        impl Drop for Caller {
            fn drop(&mut self) {
                if let Some(token) = self.0.take() {
                    token.cancel();
                }
            }
        }
        let cancel = cancel.child_token();
        let mut caller = Caller(Some(cancel.clone()));
        let (reply, receive) = oneshot::channel();
        command
            .send(Command::SignOut(Box::new(Call {
                input,
                cancel,
                actual,
                reply,
            })))
            .await
            .map_err(|_| HostError::ShuttingDown)?;
        let result = receive.await.map_err(|_| HostError::ShuttingDown)?;
        caller.0 = None;
        result
    }
}
