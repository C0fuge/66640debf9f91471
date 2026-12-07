//! Account-owned privacy and two-step verification requests.
use super::*;
use ch_core::host::AccountPhase;
use ch_protocol::{
    dto::{PrivacyRule, PrivacyValue},
    events::AccountState,
    methods::{PrivacyGetResult, TwoFactorGetResult, TwoFactorSetParams},
};

pub(crate) enum Intent {
    GetPrivacy,
    SetPrivacy { key: String, value: PrivacyValue },
    GetTwoFactor,
    SetTwoFactor(TwoFactorSetParams),
}

impl Intent {
    fn method(&self) -> &'static str {
        match self {
            Self::GetPrivacy => "privacy.get",
            Self::SetPrivacy { .. } => "privacy.set",
            Self::GetTwoFactor => "two_factor.get",
            Self::SetTwoFactor(_) => "two_factor.set",
        }
    }

    fn write(&self) -> bool {
        matches!(self, Self::SetPrivacy { .. } | Self::SetTwoFactor(_))
    }

    fn valid(&self) -> bool {
        match self {
            Self::SetPrivacy { key, value } => is_valid_id(key) && value.is_known(),
            Self::SetTwoFactor(params) => [
                (&params.current_password, 1024),
                (&params.new_password, 1024),
                (&params.hint, 1024),
                (&params.email, 320),
            ]
            .into_iter()
            .all(|(value, max)| value.as_ref().is_none_or(|value| value.len() <= max)),
            _ => true,
        }
    }

    fn params(&self, account: &str) -> Result<Value> {
        match self {
            Self::SetPrivacy { key, value } => {
                Ok(json!({"account_id":account,"key":key,"value":value}))
            }
            Self::SetTwoFactor(params) => {
                serde_json::to_value(params).map_err(|_| Failure::Invalid)
            }
            _ => Ok(json!({"account_id":account})),
        }
    }
}

#[derive(Clone)]
struct Original {
    owner: AccountStorageObservation,
    run: CancellationToken,
    caps: Arc<Capabilities>,
    me: String,
}

impl Original {
    fn check(&self, service: &Service, capability: &str) -> Result<()> {
        if service.core.storage_failed() {
            return Err(Failure::StorageUnavailable);
        }
        if service.stop.is_cancelled() || self.owner.is_revoked() || self.run.is_cancelled() {
            return Err(Failure::Unavailable);
        }
        let owner = self.owner.owner();
        let host = service.core.host();
        let account = host
            .account(&owner.plugin_id, &owner.account_id)
            .ok_or(Failure::Unavailable)?;
        let caps = host
            .plugin_state(&owner.plugin_id)
            .and_then(|state| state.capabilities().cloned())
            .ok_or(Failure::Unavailable)?;
        if account.phase != AccountPhase::Running
            || account.state != AccountState::Connected
            || account.reconnecting
        {
            return Err(Failure::Unavailable);
        }
        if account.me.as_ref().map(|me| me.id.as_str()) != Some(self.me.as_str())
            || !Arc::ptr_eq(&caps, &self.caps)
        {
            return Err(Failure::Conflict);
        }
        if !caps.has(capability) {
            return Err(Failure::Unsupported);
        }
        Ok(())
    }
}

pub(super) struct Job {
    original: Original,
    intent: Intent,
    caller: CancellationToken,
    _write: Option<WriteGuard>,
}

struct WriteGuard {
    active: Arc<Mutex<BTreeSet<String>>>,
    account: String,
}

impl Drop for WriteGuard {
    fn drop(&mut self) {
        self.active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.account);
    }
}

fn project_privacy(rule: PrivacyRule) -> Result<Value> {
    if !is_valid_id(&rule.key)
        || rule.label.len() > 1024
        || rule.label.is_empty()
        || !(1..=3).contains(&rule.choices.len())
        || !rule.choices.contains(&rule.value)
        || rule.choices.iter().any(|value| !value.is_known())
        || rule
            .choices
            .iter()
            .take(2)
            .enumerate()
            .any(|(i, value)| rule.choices[i + 1..].contains(value))
    {
        return Err(Failure::Internal);
    }
    Ok(json!({"key":rule.key,"label":rule.label,"value":rule.value,"choices":rule.choices}))
}

impl Service {
    pub(crate) async fn account_control(
        self: &Arc<Self>,
        account: String,
        intent: Intent,
        caller: CancellationToken,
    ) -> Result<Value> {
        self.admit_sign_out_sibling(&account);
        if !is_valid_id(&account) || !intent.valid() {
            return Err(Failure::Invalid);
        }
        if caller.is_cancelled() {
            return Err(Failure::Unavailable);
        }
        let owner = self
            .core
            .accounts()
            .storage_observation_for(&account)
            .await?;
        let plugin = &owner.owner().plugin_id;
        let host = self.core.host();
        let run = host
            .connected_account_token(plugin, &account)
            .ok_or(Failure::Unavailable)?;
        let caps = host
            .plugin_state(plugin)
            .and_then(|state| state.capabilities().cloned())
            .ok_or(Failure::Unavailable)?;
        let me = host
            .account(plugin, &account)
            .and_then(|state| state.me)
            .map(|who| who.id)
            .filter(|id| is_valid_id(id))
            .ok_or(Failure::Unavailable)?;
        let write = if intent.write() {
            let active = self.account_control_writes.clone();
            if !active
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(account.clone())
            {
                return Err(Failure::Conflict);
            }
            Some(WriteGuard { active, account })
        } else {
            None
        };
        self.admit(super::Job::AccountControl(Box::new(Job {
            original: Original {
                owner,
                run,
                caps,
                me,
            },
            intent,
            caller,
            _write: write,
        })))
        .await
    }

    pub(super) async fn account_control_work(
        self: &Arc<Self>,
        job: Job,
        life: Arc<Life>,
    ) -> Result<Value> {
        let Job {
            original,
            intent,
            caller,
            _write,
        } = job;
        let method = intent.method();
        let capability = ch_protocol::method(method)
            .and_then(|m| m.capability)
            .ok_or(Failure::Internal)?;
        let owner = original.owner.owner();
        let write = intent.write();
        let params = intent.params(&owner.account_id)?;
        // Drop the input struct before awaiting, particularly when it contains a password.
        drop(intent);
        original.check(self, capability)?;
        let binding = self
            .core
            .accounts()
            .storage_binding_for_observation(&original.owner)
            .await?;
        let expected = original.clone();
        let service = self.clone();
        self.read("account_control_scope", life.clone(), binding, move |_| {
            expected.check(&service, capability)
        })
        .await?;
        original.check(self, capability)?;
        if caller.is_cancelled() {
            return Err(Failure::Unavailable);
        }
        let cancel = original.run.child_token();
        let call =
            self.core
                .host()
                .call_raw(&owner.plugin_id, method, params, Some(cancel.clone()));
        tokio::pin!(call);
        let raw = tokio::select! { biased;
            _ = self.stop.cancelled() => { cancel.cancel(); call.as_mut().await },
            _ = caller.cancelled() => { cancel.cancel(); call.as_mut().await },
            result = call.as_mut() => result,
        }
        .map_err(|error| {
            if write && !ordinary_actions::definite(&error) {
                Failure::OutcomeUnknown
            } else {
                Failure::from(&error)
            }
        })?;
        original.check(self, capability).map_err(|error| {
            if write {
                Failure::OutcomeUnknown
            } else {
                error
            }
        })?;
        self.core
            .accounts()
            .storage_binding_for_observation(&original.owner)
            .await
            .map_err(|error| {
                if write {
                    Failure::OutcomeUnknown
                } else {
                    Failure::from(error)
                }
            })?;
        original.check(self, capability).map_err(|error| {
            if write {
                Failure::OutcomeUnknown
            } else {
                error
            }
        })?;
        match method {
            "privacy.get" => {
                let result: PrivacyGetResult =
                    serde_json::from_value(raw).map_err(|_| Failure::Internal)?;
                if result.rules.len() > 64
                    || result
                        .rules
                        .iter()
                        .map(|rule| &rule.key)
                        .collect::<BTreeSet<_>>()
                        .len()
                        != result.rules.len()
                {
                    return Err(Failure::Internal);
                }
                let rules = result
                    .rules
                    .into_iter()
                    .map(project_privacy)
                    .collect::<Result<Vec<_>>>()?;
                Ok(json!({"accountId":owner.account_id,"rules":rules}))
            }
            "two_factor.get" => {
                let limit = if owner.plugin_id == "telegram" {
                    match raw["ext"]["telegram"]["two_factor_limit"].as_str() {
                        Some("passport") => Some("passport"),
                        Some("pending_email") => Some("pendingEmail"),
                        Some("algorithm") => Some("algorithm"),
                        _ => None,
                    }
                } else {
                    None
                };
                let result: TwoFactorGetResult =
                    serde_json::from_value(raw).map_err(|_| Failure::Internal)?;
                if result.hint.as_ref().is_some_and(|hint| hint.len() > 1024) {
                    return Err(Failure::Internal);
                }
                Ok(
                    json!({"accountId":owner.account_id,"enabled":result.enabled,"hint":result.hint,"hasRecoveryEmail":result.has_recovery_email,"limit":limit}),
                )
            }
            _ if raw.as_object().is_some_and(|value| value.is_empty()) => Ok(Value::Null),
            _ => Err(Failure::OutcomeUnknown),
        }
    }
}
