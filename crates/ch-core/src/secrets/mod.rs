//! OS keyring implementation of the host's SecretStore. One credential per (plugin namespace,
//! account) contains a JSON map. Replacing the credential changes its values and key list
//! together. Runtime secrets and x-secret settings use the runtime's distinct namespaces.
//! All keyring calls run on blocking threads. The desktop core owns writes to its namespace.

#[cfg(all(target_os = "linux", feature = "keyring"))]
mod os;
#[cfg(target_os = "linux")]
mod profile;
#[cfg(target_os = "linux")]
pub use profile::KeyringProfile;
pub(crate) mod backup;

pub use backup::{BackupCredentialAccounts, BackupCredentials, BackupCredentialsError};
#[cfg(target_os = "linux")]
mod restore;
#[cfg(target_os = "linux")]
pub use restore::install_backup_credentials;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};

use async_trait::async_trait;

use crate::host::{SecretError, SecretStore};

/// Secret Service application name.
pub const SERVICE: &str = "contact-hub-ng";

#[cfg(all(target_os = "linux", any(feature = "keyring", test)))]
fn restored_service(nonce: &str) -> String {
    format!("{SERVICE}.restored.{nonce}")
}

/// Synchronous operations on one credential. Implementations must never log secret values.
pub trait KeyringBackend: Send + Sync + 'static {
    fn get(&self, service: &str, user: &str) -> Result<Option<String>, SecretError>;
    fn set(&self, service: &str, user: &str, value: &str) -> Result<(), SecretError>;
    fn delete(&self, service: &str, user: &str) -> Result<(), SecretError>;
}

type Secrets = BTreeMap<String, String>;

// Multiple store handles in the same process may share a backend. The blocking operation owns
// this guard even if the async caller is cancelled while Secret Service is answering.
static KEYRING_LOCK: Mutex<()> = Mutex::new(());
// All application handles for the same credential share generation invalidation.
static RUNTIME_EPOCHS: OnceLock<crate::host::RuntimeEpochs> = OnceLock::new();
fn runtime_epochs() -> &'static crate::host::RuntimeEpochs {
    RUNTIME_EPOCHS.get_or_init(Default::default)
}

fn account_user(plugin: &str, account: &str) -> String {
    let enc = |s: &str| s.replace('%', "%25").replace(':', "%3A");
    format!("account:{}:{}", enc(plugin), enc(account))
}

fn unavailable() -> SecretError {
    SecretError("OS keyring unavailable or locked".into())
}

/// Persistent SecretStore backed by the system credential store.
pub struct KeyringSecretStore {
    service: String,
    backend: Arc<dyn KeyringBackend>,
    issuer: Arc<()>,
    #[cfg(target_os = "linux")]
    profile: Option<Arc<KeyringProfile>>,
}

impl std::fmt::Debug for KeyringSecretStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeyringSecretStore").finish_non_exhaustive()
    }
}

impl KeyringSecretStore {
    /// Prepare a keyring for an existing historical profile.
    /// Core validates the profile and probes Secret Service before using this store.
    pub async fn open() -> Result<Self, SecretError> {
        #[cfg(all(target_os = "linux", feature = "keyring"))]
        { Ok(Self::pending(SERVICE.into(), Arc::new(os::OsKeyring), None)) }
        #[cfg(not(all(target_os = "linux", feature = "keyring")))]
        Err(unavailable())
    }

    /// Prepare the desktop store from the exact locked profile's original files.
    /// Core verifies their witnesses on its actual database before probing the keyring.
    pub async fn open_for_profile(directory: Arc<crate::runtime::DataDirectoryLock>) -> Result<Self, SecretError> {
        #[cfg(all(target_os = "linux", feature = "keyring"))]
        { Self::open_profile_backend(directory, Arc::new(os::OsKeyring)).await }
        #[cfg(not(all(target_os = "linux", feature = "keyring")))]
        { let _ = directory; Err(unavailable()) }
    }

    #[cfg(all(target_os = "linux", any(feature = "keyring", test)))]
    fn pending(
        service: String,
        backend: Arc<dyn KeyringBackend>,
        original: Option<(Arc<crate::runtime::DataDirectoryLock>, Arc<ch_db::profile_keyring::ProfileKeyring>)>,
    ) -> Self {
        let profile = KeyringProfile::new(service.clone(), backend.clone(), original);
        Self { service, backend, issuer: Arc::new(()), profile: Some(profile) }
    }

    #[cfg(all(target_os = "linux", any(feature = "keyring", test)))]
    async fn open_profile_backend(
        directory: Arc<crate::runtime::DataDirectoryLock>,
        backend: Arc<dyn KeyringBackend>,
    ) -> Result<Self, SecretError> {
        tokio::task::spawn_blocking(move || {
            let profile = directory.profile_keyring().map_err(|_| SecretError(
                "Application profile credential identity is missing or invalid".into()))?;
            let service = profile
                .namespace()
                .map_or_else(|| SERVICE.to_owned(), |id| restored_service(&id));
            Ok(Self::pending(service, backend, Some((directory, Arc::new(profile)))))
        }).await.map_err(|_| unavailable())?
    }

    /// Supply an isolated credential backend (e.g. in tests).
    pub fn with_backend(service: &str, backend: Arc<dyn KeyringBackend>) -> Self {
        Self {
            service: service.into(),
            backend,
            issuer: Arc::new(()),
            #[cfg(target_os = "linux")]
            profile: None,
        }
    }

    async fn run<T: Send + 'static>(
        &self,
        f: impl FnOnce(&dyn KeyringBackend, &str) -> Result<T, SecretError> + Send + 'static,
    ) -> Result<T, SecretError> {
        #[cfg(target_os = "linux")]
        if self.profile.as_ref().is_some_and(|profile| !profile.ready()) {
            return Err(SecretError("OS keyring requires a validated Core profile".into()));
        }
        let backend = Arc::clone(&self.backend);
        let service = self.service.clone();
        tokio::task::spawn_blocking(move || {
            let _guard = KEYRING_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            // Backends may include invalid input or credential bytes in diagnostics.
            f(&*backend, &service).map_err(|_| unavailable())
        })
        .await
        .map_err(|_| unavailable())?
    }

    fn read(b: &dyn KeyringBackend, service: &str, user: &str) -> Result<Secrets, SecretError> {
        match b.get(service, user)? {
            Some(encoded) => serde_json::from_str(&encoded).map_err(|_| unavailable()),
            None => Ok(Secrets::new()),
        }
    }

    async fn update(
        &self,
        plugin: &str,
        account: &str,
        key: String,
        value: Option<String>,
    ) -> Result<(), SecretError> {
        let user = account_user(plugin, account);
        let plugin = plugin.to_owned();
        let account = account.to_owned();
        self.run(move |b, service| {
            runtime_epochs().mutate(service, &user);
            if let Some(plugin) = plugin.strip_suffix("/settings") {
                runtime_epochs().mutate(service, &account_user(plugin, &account));
            }
            let mut secrets = Self::read(b, service, &user)?;
            match value {
                Some(v) => {
                    secrets.insert(key, v);
                }
                None if secrets.remove(&key).is_none() => return Ok(()),
                None => {}
            }
            if secrets.is_empty() {
                return b.delete(service, &user);
            }
            let encoded = serde_json::to_string(&secrets).map_err(|_| unavailable())?;
            b.set(service, &user, &encoded)
        })
        .await
    }
}

#[async_trait]
impl SecretStore for KeyringSecretStore {
    #[cfg(target_os = "linux")]
    fn keyring_profile(&self) -> Option<Arc<KeyringProfile>> {
        self.profile.clone()
    }

    async fn capture_backup_credentials(
        &self,
        accounts: BackupCredentialAccounts,
    ) -> Result<BackupCredentials, BackupCredentialsError> {
        self.run(move |backend, service| {
            Ok(accounts.capture(|plugin, account| {
                let encoded = backend
                    .get(service, &account_user(plugin, account))
                    .map_err(|_| BackupCredentialsError::StoreUnavailable)?;
                backup::Values::from_keyring(encoded.as_deref())
            }))
        })
        .await
        .map_err(|_| BackupCredentialsError::StoreUnavailable)?
    }

    async fn original_runtime_bundle(
        &self,
        plugin: &str,
        account: &str,
    ) -> Result<Option<crate::host::OriginalRuntimeBundle>, SecretError> {
        let plugin = plugin.to_owned();
        let account = account.to_owned();
        let user = account_user(&plugin, &account);
        let issuer = self.issuer.clone();
        self.run(move |b, service| {
            let values = Self::read(b, service, &user)?;
            let Some(epoch) = runtime_epochs().observe(service, &user) else {
                return Ok(None);
            };
            let observed = crate::host::OriginalRuntimeSecrets::capture(
                issuer, epoch, plugin, account, &values,
            );
            Ok(Some(crate::host::OriginalRuntimeBundle {
                values,
                observed,
            }))
        })
        .await
    }
    async fn delete_original_runtime(
        &self,
        original: crate::host::OriginalRuntimeDelete,
    ) -> Result<(), SecretError> {
        let user = account_user(original.plugin(), original.account());
        let issuer = self.issuer.clone();
        self.run(move |b, service| {
            original.check_store(&issuer)?;
            let mut values = Self::read(b, service, &user)?;
            if values.remove(original.key()).is_none() {
                return Err(unavailable());
            }
            if values.is_empty() {
                b.delete(service, &user)
            } else {
                let encoded = serde_json::to_string(&values).map_err(|_| unavailable())?;
                b.set(service, &user, &encoded)
            }
        })
        .await
    }

    async fn get_all(&self, plugin: &str, account: &str) -> Result<Secrets, SecretError> {
        let user = account_user(plugin, account);
        self.run(move |b, s| Self::read(b, s, &user)).await
    }
    async fn set(
        &self,
        plugin: &str,
        account: &str,
        key: &str,
        value: &str,
    ) -> Result<(), SecretError> {
        self.update(plugin, account, key.into(), Some(value.into()))
            .await
    }
    async fn delete(&self, plugin: &str, account: &str, key: &str) -> Result<(), SecretError> {
        self.update(plugin, account, key.into(), None).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Fake(Mutex<BTreeMap<(String, String), String>>, std::sync::atomic::AtomicUsize);

    impl KeyringBackend for Fake {
        fn get(&self, service: &str, user: &str) -> Result<Option<String>, SecretError> {
            if user == "service-probe" {
                self.1.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            Ok(self
                .0
                .lock()
                .unwrap()
                .get(&(service.into(), user.into()))
                .cloned())
        }
        fn set(&self, service: &str, user: &str, value: &str) -> Result<(), SecretError> {
            if value.contains("simulate-failure") {
                return Err(SecretError(value.into()));
            }
            self.0
                .lock()
                .unwrap()
                .insert((service.into(), user.into()), value.into());
            Ok(())
        }
        fn delete(&self, service: &str, user: &str) -> Result<(), SecretError> {
            self.0
                .lock()
                .unwrap()
                .remove(&(service.into(), user.into()));
            Ok(())
        }
    }

    #[tokio::test]
    async fn secret_map_is_isolated_atomic_and_redacted() {
        let backend = Arc::new(Fake::default());
        let s = KeyringSecretStore::with_backend("test", backend.clone());
        let s2 = KeyringSecretStore::with_backend("test", backend);
        let (a, b) = tokio::join!(
            s.set("p:a", "b", "one", "x"),
            s2.set("p:a", "b", "two", "y")
        );
        a.unwrap();
        b.unwrap();
        assert_eq!(s.get_all("p:a", "b").await.unwrap().len(), 2);
        for (p, a) in [("p", "a:b"), ("p%3Aa", "b"), ("p:a/settings", "b")] {
            assert!(s.get_all(p, a).await.unwrap().is_empty());
        }
        let err = s
            .set("p:a", "b", "one", "simulate-failure")
            .await
            .unwrap_err();
        assert!(!format!("{s:?} {err:?} {err}").contains("simulate-failure"));
        assert_eq!(s.get_all("p:a", "b").await.unwrap()["one"], "x");
        s.delete("p:a", "b", "one").await.unwrap();
        s.delete("p:a", "b", "two").await.unwrap();
        s.delete("p:a", "b", "two").await.unwrap();
        assert!(s.get_all("p:a", "b").await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn backup_capture_reads_original_service_without_mutating_keyring() {
        let backend = Arc::new(Fake::default());
        let store = KeyringSecretStore::with_backend("source-fixture", backend.clone());
        let foreign = KeyringSecretStore::with_backend("foreign-fixture", backend.clone());
        for (owner, namespace, value) in [
            (&store, "telegram", "fixture-runtime"),
            (&store, "telegram/settings", "fixture-setting"),
            (&foreign, "telegram", "fixture-foreign"),
        ] {
            owner
                .set(namespace, "exact:%", "api_hash", value)
                .await
                .unwrap();
        }
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE account (account_id TEXT PRIMARY KEY, plugin_id TEXT);
             INSERT INTO account VALUES ('exact:%', 'telegram');",
        )
        .unwrap();
        let accounts = || BackupCredentialAccounts::from_database(&db).unwrap();
        let before = backend.0.lock().unwrap().clone();
        let bundle = store.capture_backup_credentials(accounts()).await.unwrap();
        let payload = String::from_utf8(bundle.encode().unwrap()).unwrap();
        assert!(payload.contains("fixture-runtime"));
        assert!(payload.contains("fixture-setting"));
        assert!(!payload.contains("fixture-foreign"));
        assert!(*backend.0.lock().unwrap() == before);

        store
            .set("telegram", "exact:%", "unknown", "fixture-redaction")
            .await
            .unwrap();
        let error = store.capture_backup_credentials(accounts()).await.unwrap_err();
        assert_eq!(error, BackupCredentialsError::Invalid);
        assert!(!format!("{error} {error:?}").contains("fixture-redaction"));
    }
    #[tokio::test]
    async fn original_keyring_grant_is_once_exact_namespace_and_generation_checked() {
        let backend=Arc::new(Fake::default());
        let store=KeyringSecretStore::with_backend("original-keyring-grant",backend.clone());
        let second=KeyringSecretStore::with_backend("original-keyring-grant",backend);
        store.set("telegram","owner","api_hash","original-runtime").await.unwrap();
        store.set("telegram/settings","owner","api_hash","core-setting").await.unwrap();
        let original=store.original_runtime_bundle("telegram","owner").await.unwrap().unwrap();
        let grant=original.observed.claim("api_hash").unwrap();
        assert!(original.observed.claim("api_hash").is_err());
        store.delete_original_runtime(grant).await.unwrap();
        assert!(store.get_all("telegram","owner").await.unwrap().is_empty());
        assert_eq!(store.get_all("telegram/settings","owner").await.unwrap().get("api_hash").map(String::as_str),Some("core-setting"));
        store.set("telegram","owner","api_hash","runtime-again").await.unwrap();
        let original=store.original_runtime_bundle("telegram","owner").await.unwrap().unwrap();
        let stale=original.observed.claim("api_hash").unwrap();
        second.set("telegram/settings","owner","api_hash","replacement-setting").await.unwrap();
        assert!(store.delete_original_runtime(stale).await.is_err());
        assert_eq!(store.get_all("telegram","owner").await.unwrap().get("api_hash").map(String::as_str),Some("runtime-again"));
        let original=store.original_runtime_bundle("telegram","owner").await.unwrap().unwrap();
        let foreign=original.observed.claim("api_hash").unwrap();
        assert!(second.delete_original_runtime(foreign).await.is_err());
        let original=store.original_runtime_bundle("telegram","owner").await.unwrap().unwrap();
        let denied=original.observed.claim("api_hash").unwrap().original_owner(Arc::new(||false));
        assert!(store.delete_original_runtime(denied).await.is_err());
        assert_eq!(store.get_all("telegram","owner").await.unwrap().len(),1);
    }


    #[cfg(target_os = "linux")]
    async fn checked_store(
        lock: Arc<crate::runtime::DataDirectoryLock>, backend: Arc<dyn KeyringBackend>,
    ) -> KeyringSecretStore {
        let store = KeyringSecretStore::open_profile_backend(lock.clone(), backend).await.unwrap();
        let startup = store.keyring_profile().unwrap().before_database(lock.clone()).unwrap();
        let db = ch_db::Db::open(lock.directory().join("hub.db")).unwrap();
        startup.authorize(db.conn(), &[]).unwrap();
        store
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn admitted_backup_binding_refuses_same_bytes_at_replaced_profile_names() {
        use crate::runtime::DataDirectoryLock;
        use std::{fs, sync::atomic::Ordering};

        let temporary = tempfile::tempdir().unwrap();
        let source = temporary.path().join("source.db");
        drop(ch_db::Db::open(&source).unwrap());
        let backend = Arc::new(Fake::default());
        for name in [".profile-keyring", "hub.db"] {
            let profile = temporary.path().join(format!("restored-{name}"));
            ch_db::backup::restore(&source, &profile).unwrap();
            let lock = Arc::new(DataDirectoryLock::acquire(&profile).unwrap());
            let store = KeyringSecretStore::open_profile_backend(lock.clone(), backend.clone()).await.unwrap();
            let authority = store.keyring_profile().unwrap();
            let startup = authority.before_database(lock).unwrap();
            let live = ch_db::Db::open(profile.join("hub.db")).unwrap();
            assert!(authority.check_admitted_database(live.conn()).is_err());
            startup.authorize(live.conn(), &[]).unwrap();
            authority.check_admitted_database(live.conn()).unwrap();
            let calls = backend.1.load(Ordering::Relaxed);

            let original = profile.join(name);
            let displaced = temporary.path().join(format!("held-{name}"));
            fs::rename(&original, &displaced).unwrap();
            fs::copy(displaced, original).unwrap();
            assert!(authority.check_admitted_database(live.conn()).is_err(), "{name}");
            assert_eq!(backend.1.load(Ordering::Relaxed), calls);
        }
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn identical_account_keys_in_restores_cannot_read_or_change_the_legacy_namespace() {
        use crate::runtime::DataDirectoryLock;
        use std::{fs, sync::atomic::Ordering};

        let temporary = tempfile::tempdir().unwrap();
        let data = temporary.path();
        let legacy = data.join("legacy");
        fs::create_dir(&legacy).unwrap();
        let database = legacy.join("hub.db");
        drop(ch_db::Db::open(&database).unwrap());
        let snapshot = data.join("backup.db");
        ch_db::backup::create(&database, &snapshot).unwrap();

        let backend = Arc::new(Fake::default());
        let provisioned = KeyringSecretStore::with_backend(SERVICE, backend.clone());
        provisioned.set("fixture", "owner", "credential", "legacy-runtime").await.unwrap();
        provisioned.set("fixture/settings", "owner", "credential", "legacy-setting").await.unwrap();
        let legacy_lock = Arc::new(DataDirectoryLock::acquire(&legacy).unwrap());
        let legacy_store = checked_store(legacy_lock.clone(), backend.clone()).await;
        assert_eq!(legacy_store.get_all("fixture", "owner").await.unwrap()["credential"], "legacy-runtime");

        let first = data.join("first");
        let second = data.join("second");
        ch_db::backup::restore(&snapshot, &first).unwrap();
        ch_db::backup::restore(&snapshot, &second).unwrap();
        let first_lock = Arc::new(DataDirectoryLock::acquire(&first).unwrap());
        let second_lock = Arc::new(DataDirectoryLock::acquire(&second).unwrap());
        let first_store = checked_store(first_lock.clone(), backend.clone()).await;
        let second_store = checked_store(second_lock.clone(), backend.clone()).await;
        for plugin in ["fixture", "fixture/settings"] {
            assert!(first_store.get_all(plugin, "owner").await.unwrap().is_empty());
            first_store.set(plugin, "owner", "credential", "first").await.unwrap();
            assert!(second_store.get_all(plugin, "owner").await.unwrap().is_empty());
            second_store.delete(plugin, "owner", "credential").await.unwrap();
            assert_eq!(first_store.get_all(plugin, "owner").await.unwrap()["credential"], "first");
        }
        let reopened = checked_store(first_lock.clone(), backend.clone()).await;
        assert_eq!(reopened.get_all("fixture", "owner").await.unwrap()["credential"], "first");
        assert_eq!(legacy_store.get_all("fixture", "owner").await.unwrap()["credential"], "legacy-runtime");
        assert_eq!(legacy_store.get_all("fixture/settings", "owner").await.unwrap()["credential"], "legacy-setting");

        let calls = backend.1.load(Ordering::Relaxed);
        fs::remove_file(first.join(".profile-keyring")).unwrap();
        assert!(KeyringSecretStore::open_profile_backend(first_lock, backend.clone()).await.is_err());
        assert_eq!(backend.1.load(Ordering::Relaxed), calls);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn direct_core_preserves_the_historical_service_after_validating_an_empty_profile() {
        use crate::runtime::{Core, CoreConfig};
        use std::sync::atomic::Ordering;
        let temp = tempfile::tempdir().unwrap();
        let backend = Arc::new(Fake::default());
        let ordinary = KeyringSecretStore::with_backend(SERVICE, backend.clone());
        ordinary.set("fixture", "owner", "credential", "historical").await.unwrap();
        let pending = Arc::new(KeyringSecretStore::pending(SERVICE.into(), backend.clone(), None));
        let core = Core::open(CoreConfig::new(temp.path(), pending.clone())).await.unwrap();
        assert_eq!(backend.1.load(Ordering::Relaxed), 1);
        assert_eq!(pending.get_all("fixture", "owner").await.unwrap()["credential"], "historical");
        core.shutdown().await;
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn core_rejects_unscoped_or_foreign_keyring_before_probing_a_restored_profile() {
        use crate::runtime::{Core, CoreConfig, DataDirectoryLock};
        use std::{fs, sync::atomic::Ordering};
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source");
        drop(ch_db::Db::open(&source).unwrap());
        let target = temp.path().join("target");
        let other = temp.path().join("other");
        ch_db::backup::restore(&source, &target).unwrap();
        ch_db::backup::restore(&source, &other).unwrap();
        let backend = Arc::new(Fake::default());

        let legacy = Arc::new(KeyringSecretStore::pending(SERVICE.into(), backend.clone(), None));
        let config = CoreConfig::new(&target, legacy.clone());
        assert!(Core::open(config).await.is_err());
        assert!(legacy.get_all("fixture", "owner").await.is_err());
        assert_eq!(backend.1.load(Ordering::Relaxed), 0);

        let actual = Arc::new(DataDirectoryLock::acquire(&target).unwrap());
        let other_lock = Arc::new(DataDirectoryLock::acquire(&other).unwrap());
        let store = Arc::new(KeyringSecretStore::open_profile_backend(actual.clone(), backend.clone()).await.unwrap());
        let mut config = CoreConfig::new(&other, store.clone());
        config.directory_lock = Some(other_lock);
        assert!(Core::open(config).await.is_err());
        assert_eq!(backend.1.load(Ordering::Relaxed), 0);

        let db = target.join("hub.db");
        let displaced = target.join("original.db");
        fs::rename(&db, &displaced).unwrap();
        fs::copy(displaced, db).unwrap();
        let mut config = CoreConfig::new(&target, store);
        config.directory_lock = Some(actual);
        assert!(Core::open(config).await.is_err());
        assert_eq!(backend.1.load(Ordering::Relaxed), 0);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn profile_names_are_rechecked_after_the_backend_probe() {
        use crate::runtime::{Core, CoreConfig, DataDirectoryLock};
        use std::{fs, sync::atomic::{AtomicUsize, Ordering}};

        struct ReplaceOnProbe(std::path::PathBuf, AtomicUsize);
        impl KeyringBackend for ReplaceOnProbe {
            fn get(&self, _service: &str, user: &str) -> Result<Option<String>, SecretError> {
                assert_eq!(user, "service-probe");
                self.1.fetch_add(1, Ordering::Relaxed);
                let path = self.0.join("hub.db");
                let displaced = self.0.join("displaced.db");
                fs::rename(&path, &displaced).unwrap();
                fs::copy(displaced, path).unwrap();
                Ok(None)
            }
            fn set(&self, _: &str, _: &str, _: &str) -> Result<(), SecretError> { unreachable!() }
            fn delete(&self, _: &str, _: &str) -> Result<(), SecretError> { unreachable!() }
        }

        let empty = tempfile::tempdir().unwrap();
        let directory = Arc::new(DataDirectoryLock::acquire(empty.path()).unwrap());
        let backend = Arc::new(ReplaceOnProbe(empty.path().to_owned(), AtomicUsize::new(0)));
        let store = Arc::new(KeyringSecretStore::open_profile_backend(directory.clone(), backend.clone()).await.unwrap());
        let mut config = CoreConfig::new(empty.path(), store.clone());
        config.directory_lock = Some(directory);
        assert!(Core::open(config).await.is_err());
        assert_eq!(backend.1.load(Ordering::Relaxed), 1);
        assert!(store.get_all("fixture", "owner").await.is_err());
    }

}
