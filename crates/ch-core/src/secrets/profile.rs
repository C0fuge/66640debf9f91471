use super::{KEYRING_LOCK, KeyringBackend, SecretError, unavailable};
use crate::runtime::DataDirectoryLock;
use ch_db::profile_keyring::ProfileKeyring;
use rusqlite::Connection;
use std::{
    io,
    path::Path,
    sync::{Arc, OnceLock, PoisonError},
};

fn invalid() -> SecretError {
    SecretError("Application profile credential identity is missing or invalid".into())
}

/// Opaque production keyring startup policy used by Core composition.
#[doc(hidden)]
pub struct KeyringProfile {
    service: String,
    backend: Arc<dyn KeyringBackend>,
    original: Option<(Arc<DataDirectoryLock>, Arc<ProfileKeyring>)>,
    admitted: OnceLock<KeyringBinding>,
}

pub(crate) struct KeyringStartup {
    authority: Arc<KeyringProfile>,
    binding: KeyringBinding,
}

struct KeyringBinding {
    directory: Arc<DataDirectoryLock>,
    evidence: Arc<ProfileKeyring>,
}

impl KeyringBinding {
    fn check(&self, database: &Connection) -> Result<(), SecretError> {
        self.directory
            .check_keyring_database(&self.evidence, database)
            .map_err(|_| invalid())
    }
}

impl KeyringProfile {
    #[cfg(any(feature = "keyring", test))]
    pub(super) fn new(
        service: String,
        backend: Arc<dyn KeyringBackend>,
        original: Option<(Arc<DataDirectoryLock>, Arc<ProfileKeyring>)>,
    ) -> Arc<Self> {
        Arc::new(Self {
            service,
            backend,
            original,
            admitted: OnceLock::new(),
        })
    }

    pub(super) fn ready(&self) -> bool {
        self.admitted.get().is_some()
    }

    pub(crate) fn check_admitted_database(&self, database: &Connection) -> Result<(), SecretError> {
        self.admitted.get().ok_or_else(invalid)?.check(database)
    }

    pub(crate) fn owner(
        &self,
        path: &Path,
        supplied: Option<Arc<DataDirectoryLock>>,
    ) -> io::Result<Arc<DataDirectoryLock>> {
        let directory = match (&self.original, supplied) {
            (Some((expected, _)), Some(actual)) if !Arc::ptr_eq(expected, &actual) => {
                return Err(io::Error::other(
                    "keyring belongs to a different profile lock",
                ));
            }
            (_, Some(actual)) => actual,
            (Some((expected, _)), None) => expected.clone(),
            (None, None) => Arc::new(DataDirectoryLock::acquire(path)?),
        };
        directory.check_for(path)?;
        Ok(directory)
    }

    pub(crate) fn before_database(
        self: &Arc<Self>,
        directory: Arc<DataDirectoryLock>,
    ) -> Result<KeyringStartup, SecretError> {
        if self.ready() {
            return Err(invalid());
        }
        let evidence = if let Some((expected, evidence)) = &self.original {
            if !Arc::ptr_eq(expected, &directory) {
                return Err(invalid());
            }
            match directory
                .first_keyring_database(evidence)
                .map_err(|_| invalid())?
            {
                Some(created) => Arc::new(created),
                None => evidence.clone(),
            }
        } else {
            let evidence = directory.profile_keyring().map_err(|_| invalid())?;
            if evidence.namespace().is_some() {
                return Err(invalid());
            }
            Arc::new(evidence)
        };
        Ok(KeyringStartup {
            authority: self.clone(),
            binding: KeyringBinding { directory, evidence },
        })
    }
}

impl KeyringStartup {
    pub(crate) fn check(&self, database: &Connection) -> Result<(), SecretError> {
        self.binding.check(database)
    }

    pub(crate) fn authorize(
        self,
        ingest: &Connection,
        other_databases: &[&Connection],
    ) -> Result<(), SecretError> {
        let databases = || std::iter::once(ingest).chain(other_databases.iter().copied());
        let _guard = KEYRING_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        if self.authority.ready() {
            return Err(invalid());
        }
        for database in databases() {
            self.check(database)?;
        }
        self.authority
            .backend
            .get(&self.authority.service, "service-probe")
            .map_err(|_| unavailable())?;
        for database in databases() {
            self.check(database)?;
        }
        self.authority
            .admitted
            .set(self.binding)
            .map_err(|_| invalid())
    }
}
