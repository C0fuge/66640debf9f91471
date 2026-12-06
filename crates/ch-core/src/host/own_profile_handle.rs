//! ADR0073 consumer seam. A received tuple is never caller-constructible authority.
use super::*;
use crate::host::supervisor::own_profile::{Call, Input, Output};
use crate::host::{
    OwnProfileOrigin, OwnProfileOutcome, OwnProfilePatch, OwnProfileRead, OwnProfileReview,
    OwnProfileUpdate, OwnProfileWorkOwner,
};
use std::time::{Duration, Instant};
impl HostHandle {
    /// Capture the exact original account before read projection. This holds no
    /// DB binding, file lease, network task or human-wait job.
    pub async fn capture_own_profile_origin(
        &self,
        storage: crate::runtime::AccountStorageObservation,
    ) -> Result<OwnProfileOrigin, HostError> {
        let owner = storage.owner();
        self.invalidate_pinned_order_authority(&owner.plugin_id,&owner.account_id);
        self.invalidate_folder_rules_authority(&owner.plugin_id,&owner.account_id);
        self.0
            .registry
            .own_profile_admissions
            .invalidate(&owner.plugin_id, Some(&owner.account_id));
        let producer = self
            .source_producer(&owner.plugin_id, &owner.account_id)
            .await?;
        match self
            .own_profile_call(
                Input::Capture {
                    producer,
                    storage: Box::new(storage),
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
    /// App must pass its SAME admitted four-job allocation, captured before
    /// awaits. A successful read retains it through projection; into_parts then
    /// yields the lease-free one-use review for human waiting.
    pub async fn read_original_own_profile(
        &self,
        origin: &OwnProfileOrigin,
        cancel: CancellationToken,
        actual: OwnProfileWorkOwner,
        app_deadline: Instant,
    ) -> Result<OwnProfileRead, HostError> {
        let deadline = app_deadline.min(Instant::now() + Duration::from_secs(60));
        self.invalidate_pinned_order_authority(&origin.storage().owner().plugin_id,origin.account_id());
        self.invalidate_folder_rules_authority(&origin.storage().owner().plugin_id,origin.account_id());
        self.revoke_clear_history(
            origin.plugin(),
            "profile.get",
            &serde_json::json!({"account_id":origin.account_id()}),
        );
        self.revoke_chat_leave(
            origin.plugin(),
            "profile.get",
            &serde_json::json!({"account_id":origin.account_id()}),
        );
        let admission = self
            .0
            .registry
            .own_profile_admissions
            .revoke(origin.plugin(), Some(origin.account_id()));
        let actual = origin
            .storage()
            .retain_original_work(actual)
            .map_err(|_| HostError::ShuttingDown)?;
        match self
            .own_profile_call(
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
    /// Local immutable Review consumes the observed read before sibling
    /// invalidation and performs no network operation or authority renewal.
    pub fn review_original_own_profile_update(
        &self,
        mut review: OwnProfileReview,
        patch: OwnProfilePatch,
    ) -> Result<OwnProfileUpdate, HostError> {
        self.invalidate_pinned_order_authority(review.origin().plugin(),review.origin().account_id());
        self.invalidate_folder_rules_authority(review.origin().plugin(),review.origin().account_id());
        if !review.can_edit() {
            return Err(HostError::code(
                ch_protocol::ErrorCode::Unavailable,
                "original own profile read unavailable",
            ));
        }
        let admission = self.0.registry.own_profile_admissions.consume(
            review.origin().plugin(),
            review.origin().account_id(),
            &review.admission,
        )?;
        review.admission = admission;
        self.revoke_clear_history(
            review.origin().plugin(),
            "profile.update",
            &serde_json::json!({"account_id":review.origin().account_id()}),
        );
        self.revoke_chat_leave(
            review.origin().plugin(),
            "profile.update",
            &serde_json::json!({"account_id":review.origin().account_id()}),
        );
        OwnProfileUpdate::prepare(review, patch)
    }
    /// Consume the exact immutable Review. Final has no patch/user/tuple input.
    /// Any HostError after possible dispatch is uncertainty, never refusal.
    pub async fn update_original_own_profile(
        &self,
        update: OwnProfileUpdate,
        cancel: CancellationToken,
        actual: OwnProfileWorkOwner,
    ) -> Result<OwnProfileOutcome, HostError> {
        self.invalidate_pinned_order_authority(update.origin().plugin(),update.origin().account_id());
        self.invalidate_folder_rules_authority(update.origin().plugin(),update.origin().account_id());
        if !update.is_current() {
            return Err(HostError::code(
                ch_protocol::ErrorCode::Unavailable,
                "original own profile review unavailable",
            ));
        }
        let admission = self.0.registry.own_profile_admissions.consume(
            update.origin().plugin(),
            update.origin().account_id(),
            update.admission(),
        )?;
        self.revoke_clear_history(
            update.origin().plugin(),
            "profile.update",
            &serde_json::json!({"account_id":update.origin().account_id()}),
        );
        self.revoke_chat_leave(
            update.origin().plugin(),
            "profile.update",
            &serde_json::json!({"account_id":update.origin().account_id()}),
        );
        let actual = update
            .origin()
            .storage()
            .retain_original_work(actual)
            .map_err(|_| HostError::ShuttingDown)?;
        match self
            .own_profile_call(
                Input::Final {
                    update: Box::new(update),
                    admission,
                },
                cancel,
                Some(actual),
            )
            .await?
        {
            Output::Final(outcome) => Ok(*outcome),
            _ => Err(HostError::ShuttingDown),
        }
    }
    /// Called for external user-action admission before awaits. Own local Review
    /// and Final use their consuming sealed APIs instead, preserving their own token.
    /// This revokes authority only; retained original work is never released.
    pub fn invalidate_own_profile_authority(&self, plugin: &str, account: &str) {
        self.0
            .registry
            .own_profile_admissions
            .invalidate(plugin, Some(account));
    }
    pub(super) fn revoke_own_profile(&self, plugin: &str, method: &str, params: &Value) {
        if matches!(
            method,
            "profile.get"
                | "chats.leave"
                | "profile.update"
                | "contacts.info"
                | "contacts.set"
                | "blocked.set"
                | "lookup.username"
                | "lookup.phone"
                | "account.sign_out"
        ) {
            self.0
                .registry
                .own_profile_admissions
                .invalidate(plugin, params.get("account_id").and_then(Value::as_str));
        }
    }
    async fn own_profile_call(
        &self,
        input: Input,
        cancel: CancellationToken,
        actual: Option<OwnProfileWorkOwner>,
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
            .send(Command::OwnProfile(Box::new(Call {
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
