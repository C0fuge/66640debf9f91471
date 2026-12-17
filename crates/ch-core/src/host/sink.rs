//! The two seams between the host and the rest of the core: where events go
//! ([`EventSink`]) and where runtime secrets live ([`SecretStore`]).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use ch_protocol::events::Event;

use super::error::SecretError;
use crate::secrets::{BackupCredentialAccounts, BackupCredentials, BackupCredentialsError};

/// Receives every event a plugin emits, in the order the plugin sent them, one at a time per
/// plugin. `deliver` may be slow (it writes to the database): the host queues a bounded number
/// of events in front of it and then stops reading the plugin's stdout, so memory never grows
/// without limit (spec §16). Events sent as requests are acknowledged to the plugin after
/// `deliver` returns.
///
/// The host has already dropped events for accounts that are not started (§4.2) and updated
/// its own account state from `status` events, so the sink only has to ingest.
#[async_trait]
pub trait EventSink: Send + Sync + 'static {
    /// Ingest one event from `plugin_id`. Returning an error acknowledges the event to the
    /// plugin as `INVALID_PARAMS` (when it was a request) and logs it; the host carries on.
    async fn deliver(&self, plugin_id: &str, event: Event) -> Result<(), String>;
}

#[cfg(target_os = "linux")]
#[derive(Default)]
pub(crate) struct OwnedEventSource {
    pub read: Option<crate::runtime::IncomingReadSource>,
    pub media: Option<crate::runtime::auto_download::MediaDownloadSource>,
    pub chat_activity: Option<tokio_util::sync::CancellationToken>,
    pub local_activity: Option<tokio_util::sync::CancellationToken>,
}

#[cfg(target_os = "linux")]
#[async_trait]
pub(crate) trait OwnedEventSink: Send + Sync + 'static {
    async fn deliver_owned(
        &self,
        plugin_id: &str,
        origin: crate::runtime::LogicalOwnerObservation,
        event: Event,
    ) -> Result<(), String> {
        self.deliver_owned_with_source(plugin_id, origin, event, None).await
    }

    async fn deliver_owned_with_source(
        &self,
        plugin_id: &str,
        origin: crate::runtime::LogicalOwnerObservation,
        event: Event,
        source: Option<OwnedEventSource>,
    ) -> Result<(), String>;
}

/// A sink that drops everything (tests, tools).
#[derive(Debug, Default, Clone, Copy)]
pub struct NullSink;

#[async_trait]
impl EventSink for NullSink {
    async fn deliver(&self, _plugin_id: &str, _event: Event) -> Result<(), String> {
        Ok(())
    }
}

/// Runtime secrets per plugin and account (spec §6.2, §12.1): what a plugin stores with
/// `secrets.set` and gets back in `account.start.secrets`. The keyring implementation is a
/// later task; [`MemorySecretStore`] serves tests.
#[async_trait]
pub trait SecretStore: Send + Sync + 'static {
    /// Production keyrings require validation at Core's actual database open.
    #[cfg(target_os = "linux")]
    #[doc(hidden)]
    fn keyring_profile(&self) -> Option<Arc<crate::secrets::KeyringProfile>> {
        None
    }

    /// Explicit archive capture over the bounded original account list.
    /// A store that cannot snapshot both namespaces atomically declines capture.
    #[doc(hidden)]
    async fn capture_backup_credentials(
        &self,
        _accounts: BackupCredentialAccounts,
    ) -> Result<BackupCredentials, BackupCredentialsError> {
        Err(BackupCredentialsError::StoreUnavailable)
    }

    /// Original-purpose runtime snapshot; default stores cannot issue cleanup authority.
    #[doc(hidden)]
    async fn original_runtime_bundle(
        &self,
        _plugin: &str,
        _account: &str,
    ) -> Result<Option<super::OriginalRuntimeBundle>, SecretError> {
        Ok(None)
    }
    /// Execute a consumed exact original key deletion under the store's actual lock.
    #[doc(hidden)]
    async fn delete_original_runtime(
        &self,
        _original: super::OriginalRuntimeDelete,
    ) -> Result<(), SecretError> {
        Err(SecretError("original runtime cleanup unsupported".into()))
    }

    /// Every secret of the account.
    async fn get_all(
        &self,
        plugin_id: &str,
        account_id: &str,
    ) -> Result<BTreeMap<String, String>, SecretError>;
    /// Store (or replace) one secret.
    async fn set(
        &self,
        plugin_id: &str,
        account_id: &str,
        key: &str,
        value: &str,
    ) -> Result<(), SecretError>;
    /// Delete one secret; deleting a missing key is not an error.
    async fn delete(&self, plugin_id: &str, account_id: &str, key: &str)
    -> Result<(), SecretError>;
}

/// An in-memory [`SecretStore`].
#[derive(Default)]
pub struct MemorySecretStore {
    inner: Mutex<BTreeMap<(String, String), BTreeMap<String, String>>>,
    issuer: Arc<()>,
    epochs: super::RuntimeEpochs,
}

impl std::fmt::Debug for MemorySecretStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("MemorySecretStore")
            .finish_non_exhaustive()
    }
}

impl MemorySecretStore {
    /// Empty store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Synchronous read for assertions.
    pub fn snapshot(&self, plugin_id: &str, account_id: &str) -> BTreeMap<String, String> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&(plugin_id.to_owned(), account_id.to_owned()))
            .cloned()
            .unwrap_or_default()
    }
}

#[async_trait]
impl SecretStore for MemorySecretStore {
    async fn capture_backup_credentials(
        &self,
        accounts: BackupCredentialAccounts,
    ) -> Result<BackupCredentials, BackupCredentialsError> {
        let locked = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        accounts.capture(|plugin, account| {
            crate::secrets::backup::Values::from_memory(
                locked.get(&(plugin.to_owned(), account.to_owned())),
            )
        })
    }

    async fn original_runtime_bundle(
        &self,
        plugin: &str,
        account: &str,
    ) -> Result<Option<super::OriginalRuntimeBundle>, SecretError> {
        let locked = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let values = locked
            .get(&(plugin.into(), account.into()))
            .cloned()
            .unwrap_or_default();
        let Some(epoch) = self.epochs.observe(plugin, account) else {
            return Ok(None);
        };
        let observed = super::OriginalRuntimeSecrets::capture(
            self.issuer.clone(),
            epoch,
            plugin.into(),
            account.into(),
            &values,
        );
        drop(locked);
        Ok(Some(super::OriginalRuntimeBundle { values, observed }))
    }
    async fn delete_original_runtime(
        &self,
        original: super::OriginalRuntimeDelete,
    ) -> Result<(), SecretError> {
        let mut values = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        original.check_store(&self.issuer)?;
        let current = values
            .get_mut(&(original.plugin().into(), original.account().into()))
            .ok_or_else(|| SecretError("original runtime secret unavailable".into()))?;
        if current.remove(original.key()).is_none() {
            return Err(SecretError("original runtime secret unavailable".into()));
        }
        Ok(())
    }

    async fn get_all(
        &self,
        plugin_id: &str,
        account_id: &str,
    ) -> Result<BTreeMap<String, String>, SecretError> {
        Ok(self.snapshot(plugin_id, account_id))
    }

    async fn set(
        &self,
        plugin_id: &str,
        account_id: &str,
        key: &str,
        value: &str,
    ) -> Result<(), SecretError> {
        let mut values = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.epochs.mutate(plugin_id, account_id);
        if let Some(plugin) = plugin_id.strip_suffix("/settings") {
            self.epochs.mutate(plugin, account_id);
        }
        values
            .entry((plugin_id.to_owned(), account_id.to_owned()))
            .or_default()
            .insert(key.to_owned(), value.to_owned());
        Ok(())
    }

    async fn delete(
        &self,
        plugin_id: &str,
        account_id: &str,
        key: &str,
    ) -> Result<(), SecretError> {
        let mut values = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.epochs.mutate(plugin_id, account_id);
        if let Some(plugin) = plugin_id.strip_suffix("/settings") {
            self.epochs.mutate(plugin, account_id);
        }
        if let Some(m) = values.get_mut(&(plugin_id.to_owned(), account_id.to_owned())) {
            m.remove(key);
        }
        Ok(())
    }
}
