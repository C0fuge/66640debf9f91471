//! Credential staging for a new native restore. Scope comes from the same
//! directory and database that will be published by ch-db.

use std::io;
#[cfg(any(feature = "keyring", test))]
use std::sync::{Arc, PoisonError};

use ch_db::backup::{BackupError, RestoreCredentialSettlement, RestoreCredentialStage};

use super::BackupCredentials;
#[cfg(any(feature = "keyring", test))]
use super::{BackupCredentialAccounts, KEYRING_LOCK, KeyringBackend, restored_service};

#[cfg(any(feature = "keyring", test))]
const EXISTS: BackupError = BackupError::Invalid("restored profile already has credentials");
#[cfg(any(feature = "keyring", test))]
const MISMATCH: BackupError =
    BackupError::Invalid("backup credentials do not match restored accounts");

fn unavailable() -> BackupError {
    BackupError::Io(io::Error::other(
        "restored profile credential store unavailable",
    ))
}

#[cfg(any(feature = "keyring", test))]
fn rollback_failed() -> BackupError {
    BackupError::Io(io::Error::other(
        "restored profile credential rollback incomplete",
    ))
}

/// Install explicit backup credentials into the original unpublished profile.
/// Call inside the owned blocking restore callback. Directory publication owns
/// the returned rollback, including during cancellation or lost receipts.
pub fn install_backup_credentials(
    stage: RestoreCredentialStage<'_>,
    credentials: BackupCredentials,
) -> Result<RestoreCredentialSettlement, BackupError> {
    #[cfg(feature = "keyring")]
    {
        install(stage, credentials, Arc::new(super::os::OsKeyring))
    }
    #[cfg(not(feature = "keyring"))]
    {
        let _ = (stage, credentials);
        Err(unavailable())
    }
}

#[cfg(any(feature = "keyring", test))]
fn install(
    stage: RestoreCredentialStage<'_>,
    credentials: BackupCredentials,
    backend: Arc<dyn KeyringBackend>,
) -> Result<RestoreCredentialSettlement, BackupError> {
    let service = restored_service(&stage.namespace()?);
    let accounts =
        BackupCredentialAccounts::from_database(stage.database()).map_err(|_| MISMATCH)?;
    let entries = credentials
        .restore_entries(&accounts)
        .map_err(|_| MISMATCH)?;
    let mut attempted = Vec::new();
    {
        let _guard = KEYRING_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        stage.check()?;
        // Even a namespace omitted from the payload must start empty for this account.
        for user in entries.keys() {
            if backend
                .get(&service, user)
                .map_err(|_| unavailable())?
                .is_some()
            {
                return Err(EXISTS);
            }
        }
        let apply = (|| {
            for (user, value) in entries {
                let Some(value) = value else { continue };
                stage.check()?;
                if backend
                    .get(&service, &user)
                    .map_err(|_| unavailable())?
                    .is_some()
                {
                    return Err(EXISTS);
                }
                // A failed reply can follow an actual write. Record this exact
                // absent entry before attempting it and verify any effect.
                attempted.push((user, value));
                let (user, expected) = attempted.last().expect("new credential attempt");
                backend
                    .set(&service, user, expected)
                    .map_err(|_| unavailable())?;
                if backend
                    .get(&service, user)
                    .map_err(|_| unavailable())?
                    .as_ref()
                    != Some(expected)
                {
                    return Err(unavailable());
                }
            }
            stage.check()
        })();
        if let Err(error) = apply {
            undo(&*backend, &service, &attempted)?;
            return Err(error);
        }
    }
    Ok(RestoreCredentialSettlement::new(move || {
        let _guard = KEYRING_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        undo(&*backend, &service, &attempted)
    }))
}

#[cfg(any(feature = "keyring", test))]
fn undo(
    backend: &dyn KeyringBackend,
    service: &str,
    attempted: &[(String, String)],
) -> Result<(), BackupError> {
    let mut complete = true;
    for (user, expected) in attempted.iter().rev() {
        match backend.get(service, user) {
            Ok(None) => {}
            Ok(Some(actual)) if &actual == expected => {
                // Verify absence even if Secret Service lost its delete reply.
                let _ = backend.delete(service, user);
                complete &= matches!(backend.get(service, user), Ok(None));
            }
            // Preserve a credential whose current value we do not own.
            _ => complete = false,
        }
    }
    if complete {
        Ok(())
    } else {
        Err(rollback_failed())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        host::{MemorySecretStore, SecretError, SecretStore},
        secrets::{SERVICE, account_user},
    };
    use ch_db::backup::{self, SelectedDirectory, SelectedSnapshot};
    use std::{
        collections::BTreeMap,
        ffi::OsStr,
        fs,
        sync::{
            Mutex,
            atomic::{AtomicUsize, Ordering},
        },
    };

    #[derive(Default)]
    struct Fake {
        rows: Mutex<BTreeMap<(String, String), String>>,
        writes: AtomicUsize,
        lose_write_reply: Option<usize>,
    }

    impl KeyringBackend for Fake {
        fn get(&self, service: &str, user: &str) -> Result<Option<String>, SecretError> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .get(&(service.into(), user.into()))
                .cloned())
        }

        fn set(&self, service: &str, user: &str, value: &str) -> Result<(), SecretError> {
            self.rows
                .lock()
                .unwrap()
                .insert((service.into(), user.into()), value.into());
            if self.lose_write_reply == Some(self.writes.fetch_add(1, Ordering::SeqCst) + 1) {
                return Err(SecretError(
                    "synthetic backend failure with fixture-secret".into(),
                ));
            }
            Ok(())
        }

        fn delete(&self, service: &str, user: &str) -> Result<(), SecretError> {
            self.rows
                .lock()
                .unwrap()
                .remove(&(service.into(), user.into()));
            Ok(())
        }
    }

    struct Fixture {
        temp: tempfile::TempDir,
        snapshot: SelectedSnapshot,
        output: SelectedDirectory,
        scratch: SelectedDirectory,
        bundle: BackupCredentials,
    }

    async fn fixture(include_settings: bool) -> Fixture {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let live_path = root.join("hub.db");
        let live = ch_db::Db::open(&live_path).unwrap();
        live.conn()
            .execute_batch(
                "INSERT INTO plugin (plugin_id,name,first_seen_at,last_seen_at)
                 VALUES ('telegram','Fixture',0,0);
                 INSERT INTO account (account_id,plugin_id,enabled,state,created_at,updated_at)
                 VALUES ('original:%','telegram',1,'connected',0,0);",
            )
            .unwrap();
        let path = root.join("backup.db");
        backup::create(&live_path, &path).unwrap();
        let accounts = BackupCredentialAccounts::from_database(live.conn()).unwrap();
        let memory = MemorySecretStore::new();
        memory
            .set("telegram", "original:%", "api_hash", "fixture-runtime")
            .await
            .unwrap();
        if include_settings {
            memory
                .set(
                    "telegram/settings",
                    "original:%",
                    "api_hash",
                    "fixture-setting",
                )
                .await
                .unwrap();
        }
        let bundle = memory.capture_backup_credentials(accounts).await.unwrap();
        let private = root.join("private");
        fs::create_dir(&private).unwrap();
        Fixture {
            snapshot: SelectedSnapshot::open(&path).unwrap(),
            output: SelectedDirectory::open(root).unwrap(),
            scratch: SelectedDirectory::open(&private).unwrap(),
            temp,
            bundle,
        }
    }

    #[tokio::test]
    async fn prior_entry_even_for_empty_map_refuses_the_whole_restore() {
        let Fixture {
            temp,
            snapshot,
            output,
            scratch,
            bundle,
        } = fixture(false).await;
        let fake = Arc::new(Fake::default());
        let existing = account_user("telegram/settings", "original:%");
        let unrelated = account_user("telegram", "unrelated");
        let result = backup::restore_selected_with_credentials(
            snapshot,
            &scratch,
            &output,
            OsStr::new("restored"),
            || Ok(()),
            |stage| {
                let service = restored_service(&stage.namespace()?);
                fake.set(&service, &existing, "fixture-prior").unwrap();
                fake.set(SERVICE, &unrelated, "fixture-global").unwrap();
                let before = fake.rows.lock().unwrap().clone();
                let result = install(stage, bundle, fake.clone());
                assert!(*fake.rows.lock().unwrap() == before);
                result
            },
            |commit| commit(),
        );
        assert!(matches!(
            result,
            Err(BackupError::Invalid(
                "restored profile already has credentials"
            ))
        ));
        assert!(!temp.path().join("restored").exists());
    }

    #[tokio::test]
    async fn uncertain_second_write_rolls_back_both_exact_attempts() {
        let Fixture {
            temp,
            snapshot,
            output,
            scratch,
            bundle,
        } = fixture(true).await;
        let fake = Arc::new(Fake {
            lose_write_reply: Some(2),
            ..Fake::default()
        });
        let source_key = (SERVICE.into(), account_user("telegram", "original:%"));
        fake.rows
            .lock()
            .unwrap()
            .insert(source_key.clone(), "fixture-source".into());
        let result = backup::restore_selected_with_credentials(
            snapshot,
            &scratch,
            &output,
            OsStr::new("restored"),
            || Ok(()),
            |stage| install(stage, bundle, fake.clone()),
            |commit| commit(),
        );
        let error = result.unwrap_err();
        assert!(!format!("{error} {error:?}").contains("fixture-secret"));
        assert_eq!(fake.writes.load(Ordering::SeqCst), 2);
        assert!(
            *fake.rows.lock().unwrap() == BTreeMap::from([(source_key, "fixture-source".into())])
        );
        assert!(!temp.path().join("restored").exists());
    }

    #[tokio::test]
    async fn credentials_follow_actual_rename_even_when_receipt_is_lost() {
        for publish in [false, true] {
            let Fixture {
                temp,
                snapshot,
                output,
                scratch,
                bundle,
            } = fixture(true).await;
            let fake = Arc::new(Fake::default());
            let mut original_service = None;
            let result = backup::restore_selected_with_credentials(
                snapshot,
                &scratch,
                &output,
                OsStr::new("restored"),
                || Ok(()),
                |stage| {
                    original_service = Some(restored_service(&stage.namespace()?));
                    install(stage, bundle, fake.clone())
                },
                |commit| {
                    if publish {
                        assert_eq!(fake.rows.lock().unwrap().len(), 2);
                        commit()?;
                    }
                    Err(BackupError::Invalid("synthetic receipt failure"))
                },
            );
            assert_eq!(temp.path().join("restored").exists(), publish);
            assert_eq!(matches!(result, Err(BackupError::Published(_))), publish);
            let rows = fake.rows.lock().unwrap();
            if publish {
                let service = original_service.unwrap();
                assert_eq!(rows.len(), 2);
                for (namespace, expected) in [
                    ("telegram", "fixture-runtime"),
                    ("telegram/settings", "fixture-setting"),
                ] {
                    let user = account_user(namespace, "original:%");
                    let value: serde_json::Value =
                        serde_json::from_str(&rows[&(service.clone(), user)]).unwrap();
                    assert_eq!(value, serde_json::json!({"api_hash": expected}));
                }
            } else {
                assert!(rows.is_empty());
            }
        }
    }
}
