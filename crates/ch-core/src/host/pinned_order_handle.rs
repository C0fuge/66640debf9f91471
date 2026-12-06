//! ADR0075 consumer seam. A received tuple is never caller-constructible authority.
use super::*;
use crate::host::supervisor::pinned_order::{Call, Input, Output};
use crate::host::{
    PinnedOrderAck, PinnedOrderOrigin, PinnedOrderRead, PinnedOrderReview, PinnedOrderUpdate,
    PinnedOrderWorkOwner,
};
use std::time::{Duration, Instant};
impl HostHandle {
    /// Capture the exact original account before read projection. This holds no
    /// DB binding, file lease, network task or human-wait job.
    pub async fn capture_pinned_order_origin(
        &self,
        storage: crate::runtime::AccountStorageObservation,
    ) -> Result<PinnedOrderOrigin, HostError> {
        let admitted_deadline = Instant::now() + Duration::from_secs(60);
        let owner = storage.owner();
        self.invalidate_pinned_order_siblings(&owner.plugin_id, &owner.account_id);
        self.0
            .registry
            .pinned_order_admissions
            .invalidate(&owner.plugin_id, Some(&owner.account_id));
        let producer = self
            .source_producer(&owner.plugin_id, &owner.account_id)
            .await?;
        match self
            .pinned_order_call(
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
    /// App must pass its SAME admitted four-job allocation, captured before
    /// awaits. A successful read retains it through projection; into_review then
    /// yields the lease-free one-use review for human waiting.
    pub async fn read_original_pinned_order(
        &self,
        origin: &PinnedOrderOrigin,
        cancel: CancellationToken,
        actual: PinnedOrderWorkOwner,
        app_deadline: Instant,
    ) -> Result<PinnedOrderRead, HostError> {
        let deadline = app_deadline
            .min(origin.admitted_deadline())
            .min(Instant::now() + Duration::from_secs(60));
        self.invalidate_pinned_order_siblings(origin.plugin(), origin.account_id());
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
            .pinned_order_admissions
            .revoke(origin.plugin(), Some(origin.account_id()));
        let actual = origin
            .storage()
            .retain_original_work(actual)
            .map_err(|_| HostError::ShuttingDown)?;
        match self
            .pinned_order_call(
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
    pub fn review_original_pinned_order(
        &self,
        mut review: PinnedOrderReview,
        order: Vec<String>,
    ) -> Result<PinnedOrderUpdate, HostError> {
        if !review.can_reorder() {
            return Err(HostError::code(
                ch_protocol::ErrorCode::Unavailable,
                "original pinned order read unavailable",
            ));
        }
        let admission = self.0.registry.pinned_order_admissions.consume(
            review.origin().plugin(),
            review.origin().account_id(),
            &review.admission,
        )?;
        review.admission = admission;
        self.invalidate_pinned_order_siblings(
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
        PinnedOrderUpdate::prepare(review, order)
    }
    /// Consume the exact immutable Review. Final has no order/account/tuple input.
    /// Any HostError after possible dispatch is uncertainty, never refusal.
    pub async fn reorder_original_pinned_chats(
        &self,
        update: PinnedOrderUpdate,
        cancel: CancellationToken,
        actual: PinnedOrderWorkOwner,
    ) -> Result<PinnedOrderAck, HostError> {
        if !update.is_current() {
            return Err(HostError::code(
                ch_protocol::ErrorCode::Unavailable,
                "original pinned order review unavailable",
            ));
        }
        let admission = self.0.registry.pinned_order_admissions.consume(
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
        self.invalidate_pinned_order_siblings(
            update.origin().plugin(),
            update.origin().account_id(),
        );
        let actual = update
            .origin()
            .storage()
            .retain_original_work(actual)
            .map_err(|_| HostError::ShuttingDown)?;
        match self
            .pinned_order_call(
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
    pub fn invalidate_pinned_order_authority(&self, plugin: &str, account: &str) {
        self.0
            .registry
            .pinned_order_admissions
            .invalidate(plugin, Some(account));
    }
    pub(super) fn invalidate_pinned_order_siblings(&self, plugin: &str, account: &str) {
        self.invalidate_folder_rules_authority(plugin, account);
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
    /// All externally initiated account work fences original pinned authority,
    /// before validation/capability/serialization. Status and exact token discard
    /// are metadata-only consumer operations and never enter this RPC path.
    pub(super) fn revoke_pinned_order(&self, plugin: &str, params: &Value) {
        self.0.registry.pinned_order_admissions.invalidate(
            plugin,
            params
                .get("account_id")
                .and_then(Value::as_str)
                .filter(|account| {
                    !account.is_empty() && account.len() <= 256 && !account.contains('\0')
                }),
        );
    }
    async fn pinned_order_call(
        &self,
        input: Input,
        cancel: CancellationToken,
        actual: Option<PinnedOrderWorkOwner>,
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
            .send(Command::PinnedOrder(Box::new(Call {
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
