//! ADR0076 consumer seam. A received tuple is never caller-constructible authority.
use super::*;
use crate::host::supervisor::folder_rules::{Call, Input, Output};
use crate::host::{
    FolderRulesAck, FolderRulesOrigin, FolderRulesRead, FolderRulesReview, FolderRulesUpdate,
    FolderRulesWorkOwner,
};
use std::time::{Duration, Instant};
impl HostHandle {
    /// Capture the exact original account before read projection. This holds no
    /// DB binding, file lease, network task or human-wait job.
    pub async fn capture_folder_rules_origin(
        &self,
        storage: crate::runtime::AccountStorageObservation,
        folder_id: String,
    ) -> Result<FolderRulesOrigin, HostError> {
        let admitted_deadline = Instant::now() + Duration::from_secs(60);
        let owner = storage.owner();
        self.invalidate_folder_rules_siblings(&owner.plugin_id, &owner.account_id);
        self.0
            .registry
            .folder_rules_admissions
            .invalidate(&owner.plugin_id, Some(&owner.account_id));
        if !ch_protocol::folder_rules::canonical_folder_id(&folder_id) {
            return Err(HostError::code(
                ch_protocol::ErrorCode::InvalidParams,
                "original ordinary folder selector required",
            ));
        }
        let producer = self
            .source_producer(&owner.plugin_id, &owner.account_id)
            .await?;
        match self
            .folder_rules_call(
                Input::Capture {
                    producer,
                    storage: Box::new(storage),
                    folder_id,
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
    /// App must pass its SAME admitted four-job allocation, captured before
    /// awaits. A successful read retains it through projection; into_review then
    /// yields the lease-free one-use review for human waiting.
    pub async fn read_original_folder_rules(
        &self,
        origin: &FolderRulesOrigin,
        cancel: CancellationToken,
        actual: FolderRulesWorkOwner,
        app_deadline: Instant,
    ) -> Result<FolderRulesRead, HostError> {
        let deadline = app_deadline
            .min(origin.admitted_deadline())
            .min(Instant::now() + Duration::from_secs(60));
        self.invalidate_folder_rules_siblings(origin.plugin(), origin.account_id());
        self.revoke_clear_history(
            origin.plugin(),
            "chats.get",
            &serde_json::json!({"account_id":origin.account_id()}),
        );
        self.revoke_chat_leave(
            origin.plugin(),
            "chats.get",
            &serde_json::json!({"account_id":origin.account_id()}),
        );
        let admission = self
            .0
            .registry
            .folder_rules_admissions
            .revoke(origin.plugin(), Some(origin.account_id()));
        let actual = origin
            .storage()
            .retain_original_work(actual)
            .map_err(|_| HostError::ShuttingDown)?;
        match self
            .folder_rules_call(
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
    pub fn review_original_folder_rules(
        &self,
        mut review: FolderRulesReview,
        changes: ch_protocol::folder_rules::RuleChanges,
    ) -> Result<FolderRulesUpdate, HostError> {
        if !review.can_edit() {
            return Err(HostError::code(
                ch_protocol::ErrorCode::Unavailable,
                "original folder rules read unavailable",
            ));
        }
        let admission = self.0.registry.folder_rules_admissions.consume(
            review.origin().plugin(),
            review.origin().account_id(),
            &review.admission,
        )?;
        review.admission = admission;
        self.invalidate_folder_rules_siblings(
            review.origin().plugin(),
            review.origin().account_id(),
        );
        self.revoke_clear_history(
            review.origin().plugin(),
            "chats.get",
            &serde_json::json!({"account_id":review.origin().account_id()}),
        );
        self.revoke_chat_leave(
            review.origin().plugin(),
            "chats.get",
            &serde_json::json!({"account_id":review.origin().account_id()}),
        );
        FolderRulesUpdate::prepare(review, changes)
    }
    /// Consume the exact immutable Review. Final has no target/change/account/tuple input.
    /// Any HostError after possible dispatch is uncertainty, never refusal.
    pub async fn set_original_folder_rules(
        &self,
        update: FolderRulesUpdate,
        cancel: CancellationToken,
        actual: FolderRulesWorkOwner,
    ) -> Result<FolderRulesAck, HostError> {
        if !update.is_current() {
            return Err(HostError::code(
                ch_protocol::ErrorCode::Unavailable,
                "original folder rules review unavailable",
            ));
        }
        let admission = self.0.registry.folder_rules_admissions.consume(
            update.origin().plugin(),
            update.origin().account_id(),
            update.admission(),
        )?;
        self.revoke_clear_history(
            update.origin().plugin(),
            "chats.get",
            &serde_json::json!({"account_id":update.origin().account_id()}),
        );
        self.revoke_chat_leave(
            update.origin().plugin(),
            "chats.get",
            &serde_json::json!({"account_id":update.origin().account_id()}),
        );
        self.invalidate_folder_rules_siblings(
            update.origin().plugin(),
            update.origin().account_id(),
        );
        let actual = update
            .origin()
            .storage()
            .retain_original_work(actual)
            .map_err(|_| HostError::ShuttingDown)?;
        match self
            .folder_rules_call(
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
    pub fn invalidate_folder_rules_authority(&self, plugin: &str, account: &str) {
        self.invalidate_account_sign_out_authority(plugin,account);
        self.0
            .registry
            .folder_rules_admissions
            .invalidate(plugin, Some(account));
    }
    pub(super) fn invalidate_folder_rules_siblings(&self, plugin: &str, account: &str) {
        self.0
            .registry
            .pinned_order_admissions
            .invalidate(plugin, Some(account));
        self.0
            .registry
            .clear_admissions
            .invalidate(plugin, Some(account));
        self.0
            .registry
            .leave_admissions
            .invalidate(plugin, Some(account));
        self.0
            .registry
            .own_profile_admissions
            .invalidate(plugin, Some(account));
    }
    /// All externally initiated account work fences original folder-rules authority,
    /// before validation/capability/serialization. Status and exact token discard
    /// are metadata-only consumer operations and never enter this RPC path.
    pub(super) fn revoke_folder_rules(&self, plugin: &str, params: &Value) {
        self.0.registry.folder_rules_admissions.invalidate(
            plugin,
            params
                .get("account_id")
                .and_then(Value::as_str)
                .filter(|account| {
                    !account.is_empty() && account.len() <= 256 && !account.contains('\0')
                }),
        );
    }
    async fn folder_rules_call(
        &self,
        input: Input,
        cancel: CancellationToken,
        actual: Option<FolderRulesWorkOwner>,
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
            .send(Command::FolderRules(Box::new(Call {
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
