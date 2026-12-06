//! Actual store-issued original runtime bundle metadata, not a DTO deletion grant.
use super::SecretError;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, PoisonError},
};
use tokio_util::sync::CancellationToken;
fn unavailable() -> SecretError {
    SecretError("original runtime secret unavailable".into())
}
/// A store captures values and their generation under its actual namespace serialization.
/// Arbitrary SecretStore implementations may decline this optional original-purpose seam.
#[doc(hidden)]
pub struct OriginalRuntimeBundle {
    pub(crate) values: BTreeMap<String, String>,
    pub(crate) observed: OriginalRuntimeSecrets,
}
#[derive(Clone)]
pub(crate) struct OriginalRuntimeSecrets(Arc<Observed>);
struct Observed {
    issuer: Arc<()>,
    epoch: Arc<CancellationToken>,
    plugin: String,
    account: String,
    keys: BTreeSet<String>,
    remaining: Mutex<BTreeSet<String>>,
}
/// One consumed original key operation. No public constructor or clone.
#[doc(hidden)]
pub struct OriginalRuntimeDelete {
    original: OriginalRuntimeSecrets,
    key: String,
    owner: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
}
impl OriginalRuntimeSecrets {
    pub(crate) fn capture(
        issuer: Arc<()>,
        epoch: Arc<CancellationToken>,
        plugin: String,
        account: String,
        values: &BTreeMap<String, String>,
    ) -> Self {
        let keys = values.keys().cloned().collect::<BTreeSet<_>>();
        Self(Arc::new(Observed {
            issuer,
            epoch,
            plugin,
            account,
            remaining: Mutex::new(keys.clone()),
            keys,
        }))
    }
    pub(crate) fn supported(&self) -> bool {
        self.current()
            && self.0.keys.iter().all(|key| {
                matches!(
                    key.as_str(),
                    "api_hash" | "proxy_username" | "proxy_password"
                )
            })
    }
    pub(crate) fn current(&self) -> bool {
        !self.0.epoch.is_cancelled()
    }
    pub(crate) fn keys(&self) -> &BTreeSet<String> {
        &self.0.keys
    }
    pub(crate) fn claim(&self, key: &str) -> Result<OriginalRuntimeDelete, SecretError> {
        let mut remaining = self
            .0
            .remaining
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if !self.supported() || !remaining.remove(key) {
            return Err(unavailable());
        }
        Ok(OriginalRuntimeDelete {
            original: self.clone(),
            key: key.into(),
            owner: None,
        })
    }
}
impl OriginalRuntimeDelete {
    pub(crate) fn original_owner(mut self, check: Arc<dyn Fn() -> bool + Send + Sync>) -> Self {
        self.owner = Some(check);
        self
    }
    pub(crate) fn check_store(&self, issuer: &Arc<()>) -> Result<(), SecretError> {
        if !Arc::ptr_eq(issuer, &self.original.0.issuer)
            || !self.original.current()
            || self.owner.as_ref().is_some_and(|check| !check())
        {
            return Err(unavailable());
        }
        Ok(())
    }
    pub(crate) fn plugin(&self) -> &str {
        &self.original.0.plugin
    }
    pub(crate) fn account(&self) -> &str {
        &self.original.0.account
    }
    pub(crate) fn key(&self) -> &str {
        &self.key
    }
}
/// Only actual store serialization may inspect/change these generation tokens.
#[derive(Debug, Default)]
pub(crate) struct RuntimeEpochs(Mutex<BTreeMap<(String, String), Arc<CancellationToken>>>);
impl RuntimeEpochs {
    pub(crate) fn observe(&self, plugin: &str, account: &str) -> Option<Arc<CancellationToken>> {
        let mut entries = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        entries.retain(|_, epoch| Arc::strong_count(epoch) > 1);
        let key = (plugin.into(), account.into());
        if entries.len() >= 4096 && !entries.contains_key(&key) {
            return None;
        }
        Some(
            entries
                .entry(key)
                .or_insert_with(|| Arc::new(CancellationToken::new()))
                .clone(),
        )
    }
    pub(crate) fn mutate(&self, plugin: &str, account: &str) {
        let mut entries = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(old) = entries.get_mut(&(plugin.into(), account.into())) {
            old.cancel();
            *old = Arc::new(CancellationToken::new());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::{MemorySecretStore, SecretStore};
    #[tokio::test]
    async fn original_key_grant_is_once_and_runtime_only() {
        let store = MemorySecretStore::new();
        store
            .set("telegram", "owner", "api_hash", "synthetic")
            .await
            .unwrap();
        store
            .set("telegram/settings", "owner", "api_hash", "core-config")
            .await
            .unwrap();
        let original = store
            .original_runtime_bundle("telegram", "owner")
            .await
            .unwrap()
            .unwrap();
        assert!(original.observed.supported());
        assert_eq!(
            original.observed.keys(),
            &BTreeSet::from(["api_hash".into()])
        );
        let delete = original.observed.claim("api_hash").unwrap();
        assert!(original.observed.claim("api_hash").is_err());
        store.delete_original_runtime(delete).await.unwrap();
        assert!(store.snapshot("telegram", "owner").is_empty());
        assert_eq!(store.snapshot("telegram/settings", "owner").len(), 1);
    }
    #[tokio::test]
    async fn runtime_or_setting_replacement_vetoes_consumed_original_operation() {
        for settings in [false, true] {
            let store = MemorySecretStore::new();
            store
                .set("telegram", "owner", "api_hash", "old")
                .await
                .unwrap();
            let original = store
                .original_runtime_bundle("telegram", "owner")
                .await
                .unwrap()
                .unwrap();
            let delete = original.observed.claim("api_hash").unwrap();
            store
                .set(
                    if settings {
                        "telegram/settings"
                    } else {
                        "telegram"
                    },
                    "owner",
                    "api_hash",
                    "new",
                )
                .await
                .unwrap();
            assert!(!original.observed.current());
            assert!(store.delete_original_runtime(delete).await.is_err());
            assert_eq!(
                store.snapshot("telegram", "owner")["api_hash"],
                if settings { "old" } else { "new" }
            );
        }
    }
    #[tokio::test]
    async fn foreign_store_and_unknown_keys_cannot_supply_cleanup_authority() {
        let store = MemorySecretStore::new();
        store
            .set("telegram", "owner", "api_hash", "old")
            .await
            .unwrap();
        let original = store
            .original_runtime_bundle("telegram", "owner")
            .await
            .unwrap()
            .unwrap();
        let other = MemorySecretStore::new();
        other
            .set("telegram", "owner", "api_hash", "unrelated")
            .await
            .unwrap();
        assert!(
            other
                .delete_original_runtime(original.observed.claim("api_hash").unwrap())
                .await
                .is_err()
        );
        store
            .set("telegram", "owner", "unreviewed_key", "synthetic")
            .await
            .unwrap();
        let newer = store
            .original_runtime_bundle("telegram", "owner")
            .await
            .unwrap()
            .unwrap();
        assert!(!newer.observed.supported());
        assert!(newer.observed.claim("api_hash").is_err());
    }
}
