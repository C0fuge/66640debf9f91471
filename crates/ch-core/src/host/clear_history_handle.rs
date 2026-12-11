//! Public sealed ADR0071 API. No caller-supplied tuple or generic DTO is authority.
use super::*;
use crate::clear_history::{ClearHistoryConversation, ClearHistoryGuard, SendFence, SendLease};
use crate::host::supervisor::clear_history::{Call, Input, Output};
use crate::host::{ClearHistoryAck, ClearHistoryOrigin, ClearHistoryReview, ClearHistoryWorkOwner};
use std::time::{Duration, Instant};
impl HostHandle {
    pub(crate) fn bind_ordinary_send_fence(
        &self,
        domain: crate::clear_history::SendFence,
    ) -> Result<(), HostError> {
        self.0
            .ordinary_sends
            .set(domain)
            .map_err(|_| HostError::ShuttingDown)
    }
    pub(super) fn ordinary_send_lease(
        &self,
        plugin: &str,
        method: &str,
        params: &Value,
    ) -> Result<Option<Arc<crate::clear_history::SendLease>>, HostError> {
        if !matches!(
            method,
            "messages.send"
                | "messages.send_file"
                | "messages.send_album"
                | "messages.forward"
                | "stickers.send"
                | "gifs.send"
                | "polls.create"
                | "scheduled.send_now"
        ) {
            return Ok(None);
        }
        self.original_chat_work_lease(plugin, method, params)
    }

    pub(super) fn original_chat_work_lease(
        &self,
        plugin: &str,
        method: &str,
        params: &Value,
    ) -> Result<Option<Arc<crate::clear_history::SendLease>>, HostError> {
        let Some(domain) = self.0.ordinary_sends.get() else {
            return Ok(None);
        };
        let account = params
            .get("account_id")
            .and_then(Value::as_str)
            .filter(|v| !v.trim().is_empty())
            .ok_or_else(|| {
                HostError::code(
                    ch_protocol::ErrorCode::NotSupported,
                    "generic file inputs are unavailable without an original send target",
                )
            })?;
        let target = if method == "messages.forward" {
            "to_chat_id"
        } else {
            "chat_id"
        };
        let chat = params
            .get(target)
            .and_then(Value::as_str)
            .filter(|v| !v.trim().is_empty())
            .ok_or_else(|| {
                HostError::code(
                    ch_protocol::ErrorCode::NotSupported,
                    "generic file inputs are unavailable without an original send target",
                )
            })?;
        let reviewed=self.0.registry.plugin_state(plugin).is_some_and(|state|matches!(state,PluginState::Running {api_version,capabilities,..}
            if ch_protocol::clear_history::declarations_supported(ch_protocol::API_VERSION,&api_version,&capabilities,&["chats.get","chats.clear_history"])));
        if reviewed && !ch_protocol::clear_history::canonical_chat_id(chat) {
            return Err(HostError::code(
                ch_protocol::ErrorCode::NotSupported,
                "ordinary send target is not an original canonical chat",
            ));
        }
        Self::acquire_chat_work_lease(domain, account, chat).map(|lease| Some(Arc::new(lease)))
    }

    pub(crate) fn reviewed_comment_target_lease(
        &self,
        account: &str,
        discussion: &str,
    ) -> Result<SendLease, HostError> {
        let domain = self.0.ordinary_sends.get().ok_or(HostError::ShuttingDown)?;
        Self::acquire_chat_work_lease(domain, account, discussion)
    }

    fn acquire_chat_work_lease(
        domain: &SendFence,
        account: &str,
        chat: &str,
    ) -> Result<SendLease, HostError> {
        domain.send(account, chat).map_err(|_| {
            HostError::code(
                ch_protocol::ErrorCode::Unavailable,
                "ordinary chat work is busy",
            )
        })
    }
    /// Capture one actual canonical conversation incarnation and original owner.
    pub async fn capture_clear_history_origin(
        &self,
        observation: ClearHistoryConversation,
    ) -> Result<ClearHistoryOrigin, HostError> {
        let owner = observation.storage().owner();
        self.invalidate_pinned_order_authority(&owner.plugin_id,&owner.account_id);
        self.invalidate_folder_rules_authority(&owner.plugin_id,&owner.account_id);
        self.0.registry.leave_admissions.invalidate(&owner.plugin_id,Some(&owner.account_id));
        self.0
            .registry
            .clear_admissions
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
            .clear_history_call(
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
    pub async fn review_clear_history(
        &self,
        origin: &ClearHistoryOrigin,
        cancel: CancellationToken,
        actual: ClearHistoryWorkOwner,
        app_deadline: Instant,
    ) -> Result<ClearHistoryReview, HostError> {
        let deadline = app_deadline.min(Instant::now() + Duration::from_secs(60));
        self.invalidate_pinned_order_authority(&origin.storage().owner().plugin_id,origin.account_id());
        self.invalidate_folder_rules_authority(&origin.storage().owner().plugin_id,origin.account_id());
        self.0.registry.leave_admissions.invalidate(origin.plugin(),Some(origin.account_id()));
        let admission = self
            .0
            .registry
            .clear_admissions
            .revoke(origin.plugin(), Some(origin.account_id()));
        self.arm_clear_history_authority(origin, &admission, deadline);
        match self
            .clear_history_call(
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
    pub async fn clear_original_history(
        &self,
        review: ClearHistoryReview,
        cancel: CancellationToken,
        actual: ClearHistoryWorkOwner,
        thread: ClearHistoryWorkOwner,
        guard: ClearHistoryGuard,
    ) -> Result<ClearHistoryAck, HostError> {
        self.0.registry.leave_admissions.invalidate(review.origin().plugin(),Some(review.origin().account_id()));
        self.invalidate_pinned_order_authority(review.origin().plugin(),review.origin().account_id());
        self.invalidate_folder_rules_authority(review.origin().plugin(),review.origin().account_id());
        let admission = self.0.registry.clear_admissions.consume(
            review.origin().plugin(),
            review.origin().account_id(),
            &review.admission,
        )?;
        self.arm_clear_history_authority(review.origin(), &admission, review.expires_at());
        match self
            .clear_history_call(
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
    /// Every ordinary getter and authority-producing sibling invalidates clear
    /// authority before method/capability validation, input work or await.
    pub(super) fn revoke_clear_history(&self, plugin: &str, method: &str, params: &Value) {
        if Self::clear_history_sibling(method) {
            self.0
                .registry
                .clear_admissions
                .invalidate(plugin, params.get("account_id").and_then(Value::as_str));
        }
    }
    pub(super) fn clear_history_sibling(method: &str) -> bool {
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

    fn arm_clear_history_authority(
        &self,
        origin: &ClearHistoryOrigin,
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
            registry.clear_admissions.prune(&plugin, &account);
        });
    }
    async fn clear_history_call(
        &self,
        input: Input,
        cancel: CancellationToken,
        actual: Option<ClearHistoryWorkOwner>,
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
            .send(Command::ClearHistory(Box::new(Call {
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
