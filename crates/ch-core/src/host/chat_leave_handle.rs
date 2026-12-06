//! Public sealed ADR0074 API. No caller-supplied tuple or generic DTO is authority.
use super::*;
use crate::chat_leave::{ChatLeaveConversation, ChatLeaveGuard};
use crate::host::supervisor::chat_leave::{Call, Input, Output};
use crate::host::{ChatLeaveAck, ChatLeaveOrigin, ChatLeaveReview, ChatLeaveWorkOwner};
use std::time::{Duration, Instant};
impl HostHandle {
    /// Capture one actual canonical conversation incarnation and original owner.
    pub async fn capture_chat_leave_origin(
        &self,
        observation: ChatLeaveConversation,
    ) -> Result<ChatLeaveOrigin, HostError> {
        let owner = observation.storage().owner();
        self.invalidate_pinned_order_authority(&owner.plugin_id,&owner.account_id);
        self.invalidate_folder_rules_authority(&owner.plugin_id,&owner.account_id);
        self.invalidate_own_profile_authority(&owner.plugin_id, &owner.account_id);
        self.revoke_clear_history(
            &owner.plugin_id,
            "chats.get",
            &serde_json::json!({"account_id":owner.account_id}),
        );
        self.0
            .registry
            .leave_admissions
            .invalidate(&owner.plugin_id, Some(&owner.account_id));
        if self
            .0
            .ordinary_sends
            .get()
            .is_none_or(|domain| !observation.uses_send_fence(domain))
        {
            return Err(HostError::ShuttingDown);
        }
        let producer = self
            .source_producer(&owner.plugin_id, &owner.account_id)
            .await?;
        match self
            .chat_leave_call(
                Input::Capture {
                    producer,
                    observation,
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
    /// H0 is fixed before any await. The original App bound can only shorten it.
    /// Human waiting retains metadata only; review transport keeps the actual job.
    pub async fn review_chat_leave(
        &self,
        origin: &ChatLeaveOrigin,
        cancel: CancellationToken,
        actual: ChatLeaveWorkOwner,
        app_deadline: Instant,
    ) -> Result<ChatLeaveReview, HostError> {
        let deadline = app_deadline.min(Instant::now() + Duration::from_secs(60));
        self.invalidate_pinned_order_authority(&origin.storage().owner().plugin_id,origin.account_id());
        self.invalidate_folder_rules_authority(&origin.storage().owner().plugin_id,origin.account_id());
        let admission = self
            .0
            .registry
            .leave_admissions
            .revoke(origin.plugin(), Some(origin.account_id()));
        self.revoke_clear_history(
            origin.plugin(),
            "chats.get",
            &serde_json::json!({"account_id":origin.account_id()}),
        );
        self.invalidate_own_profile_authority(origin.plugin(), origin.account_id());
        self.arm_chat_leave_authority(origin, &admission, deadline);
        let actual = origin
            .storage()
            .retain_original_work(actual)
            .map_err(|_| HostError::ShuttingDown)?;
        match self
            .chat_leave_call(
                Input::read(origin, deadline, admission),
                cancel,
                Some(actual),
            )
            .await?
        {
            Output::Read(review) => Ok(*review),
            _ => Err(HostError::ShuttingDown),
        }
    }
    /// Consume exactly the original review. Admission never renews its deadline.
    /// Acquire the account lane, real whole-thread guard, then the typed
    /// canonical send fence; all three original guards remain actual work.
    pub async fn leave_original_chat(
        &self,
        review: ChatLeaveReview,
        cancel: CancellationToken,
        actual: ChatLeaveWorkOwner,
        thread: ChatLeaveWorkOwner,
        guard: ChatLeaveGuard,
    ) -> Result<ChatLeaveAck, HostError> {
        self.invalidate_pinned_order_authority(review.origin().plugin(),review.origin().account_id());
        self.invalidate_folder_rules_authority(review.origin().plugin(),review.origin().account_id());
        let admission = self.0.registry.leave_admissions.consume(
            review.origin().plugin(),
            review.origin().account_id(),
            &review.admission,
        )?;
        self.revoke_clear_history(
            review.origin().plugin(),
            "chats.leave",
            &serde_json::json!({"account_id":review.origin().account_id()}),
        );
        self.invalidate_own_profile_authority(
            review.origin().plugin(),
            review.origin().account_id(),
        );
        self.arm_chat_leave_authority(review.origin(), &admission, review.expires_at());
        let actual = review
            .origin()
            .storage()
            .retain_original_work(actual)
            .map_err(|_| HostError::ShuttingDown)?;
        match self
            .chat_leave_call(
                Input::Final {
                    review,
                    admission,
                    guard: Arc::new(guard),
                    thread,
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
    /// Revoke this original account's leave authority before App admission awaits.
    pub fn invalidate_chat_leave_authority(&self, plugin: &str, account: &str) {
        self.0.registry.leave_admissions.invalidate(
            plugin,
            (!account.is_empty() && account.len() <= 256 && !account.contains('\0'))
                .then_some(account),
        );
    }
    /// Every ordinary getter and authority-producing sibling invalidates leave
    /// authority before method/capability validation, input work or await.
    pub(super) fn revoke_chat_leave(&self, plugin: &str, method: &str, params: &Value) {
        if Self::chat_leave_sibling(method) {
            self.0.registry.leave_admissions.invalidate(
                plugin,
                params
                    .get("account_id")
                    .and_then(Value::as_str)
                    .filter(|account| {
                        !account.is_empty() && account.len() <= 256 && !account.contains('\0')
                    }),
            );
        }
    }
    pub(super) fn chat_leave_sibling(method: &str) -> bool {
        matches!(
            method,
            "chats.get"
                | "chats.sync"
                | "chats.set_flags"
                | "chats.set_auto_delete"
                | "chats.clear_history"
                | "chats.leave"
                | "chats.reorder_pinned"
                | "account.sign_out"
        ) || [
            "group.",
            "members.",
            "join_requests.",
            "contacts.",
            "blocked.",
            "profile.",
            "privacy.",
            "sessions.",
            "two_factor.",
            "ghost.",
            "folders.",
            "lookup.",
        ]
        .iter()
        .any(|prefix| method.starts_with(prefix))
            || ch_protocol::method(method).is_none()
    }

    fn arm_chat_leave_authority(
        &self,
        origin: &ChatLeaveOrigin,
        admission: &CancellationToken,
        deadline: Instant,
    ) {
        let token = admission.clone();
        let owner = origin.detached();
        let registry = self.0.registry.clone();
        let plugin = origin.plugin().to_owned();
        let account = origin.account_id().to_owned();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_millis(100));
            loop {
                tokio::select! {
                    _=tokio::time::sleep_until(tokio::time::Instant::from_std(deadline))=>break,
                    _=token.cancelled()=>break,
                    _=tick.tick()=>if !owner.live() {break;},
                }
            }
            token.cancel();
            registry.leave_admissions.prune(&plugin, &account);
        });
    }
    async fn chat_leave_call(
        &self,
        input: Input,
        cancel: CancellationToken,
        actual: Option<ChatLeaveWorkOwner>,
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
            .send(Command::ChatLeave(Box::new(Call {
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
