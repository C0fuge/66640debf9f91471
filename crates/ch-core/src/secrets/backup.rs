//! Credential payload for an explicitly selected, future native archive format.

use std::collections::BTreeMap;

use rusqlite::Connection;
use serde::{Deserialize, Deserializer, Serialize};

const VERSION: u8 = 1;
const MAX_ACCOUNTS: usize = 256;
const MAX_VALUE_BYTES: usize = 16 * 1024;
const MAX_TOTAL_VALUE_BYTES: usize = 256 * 1024;
const MAX_KEYRING_BYTES: usize = MAX_VALUE_BYTES * 3 * 6 + 256;

/// Credential archive failures use fixed messages and never include backend input.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum BackupCredentialsError {
    /// The account list or credential payload is invalid or outside the supported bounds.
    #[error("invalid backup credentials")]
    Invalid,
    /// The selected database account identities could not be read.
    #[error("backup credential accounts unavailable")]
    AccountsUnavailable,
    /// The source store could not capture credentials.
    #[error("backup credential store unavailable")]
    StoreUnavailable,
}

use BackupCredentialsError::{AccountsUnavailable, Invalid};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Plugin {
    Telegram,
    Max,
}

impl Plugin {
    fn id(self) -> &'static str {
        match self {
            Self::Telegram => "telegram",
            Self::Max => "max",
        }
    }
}

/// Original account identities from the SQLite database included in the backup.
pub struct BackupCredentialAccounts(BTreeMap<String, Plugin>);

impl BackupCredentialAccounts {
    pub(crate) fn matches_rows<'a>(
        &self,
        accounts: impl IntoIterator<Item = &'a ch_db::types::AccountRow>,
    ) -> bool {
        let rows: Vec<_> = accounts.into_iter().collect();
        rows.len() == self.0.len()
            && rows.iter().zip(&self.0).all(|(row, (id, plugin))| {
                row.account_id == *id && row.plugin_id == plugin.id()
            })
    }

    /// Read the exact, bounded set of supported account IDs from a held database.
    pub fn from_database(connection: &Connection) -> Result<Self, BackupCredentialsError> {
        let mut query = connection
            .prepare(
                "SELECT CASE WHEN length(CAST(account_id AS BLOB)) BETWEEN 1 AND ?2
                             THEN account_id END, plugin_id FROM main.account
                 WHERE plugin_id COLLATE BINARY IN ('telegram', 'max')
                 LIMIT ?1",
            )
            .map_err(|_| AccountsUnavailable)?;
        let mut rows = query
            .query([
                (MAX_ACCOUNTS + 1) as i64,
                ch_protocol::common::MAX_ID_BYTES as i64,
            ])
            .map_err(|_| AccountsUnavailable)?;
        let mut accounts = BTreeMap::new();
        while let Some(row) = rows.next().map_err(|_| AccountsUnavailable)? {
            let account: String = row.get(0).map_err(|_| Invalid)?;
            let plugin = match row
                .get::<_, String>(1)
                .map_err(|_| AccountsUnavailable)?
                .as_str()
            {
                "telegram" => Plugin::Telegram,
                "max" => Plugin::Max,
                _ => return Err(Invalid),
            };
            if accounts.len() == MAX_ACCOUNTS
                || !valid_account(&account)
                || accounts.insert(account, plugin).is_some()
            {
                return Err(Invalid);
            }
        }
        Ok(Self(accounts))
    }

    pub(crate) fn capture(
        self,
        mut read: impl FnMut(&str, &str) -> Result<Values, BackupCredentialsError>,
    ) -> Result<BackupCredentials, BackupCredentialsError> {
        let mut accounts = Vec::with_capacity(self.0.len());
        let mut value_bytes = 0;
        for (account_id, plugin) in self.0 {
            let settings_name = crate::runtime::settings_secret_namespace(plugin.id());
            let settings = read(&settings_name, &account_id)?;
            let runtime = read(plugin.id(), &account_id)?;
            value_bytes += settings.checked_len(plugin)? + runtime.checked_len(plugin)?;
            if value_bytes > MAX_TOTAL_VALUE_BYTES {
                return Err(Invalid);
            }
            accounts.push(AccountCredentials {
                account_id,
                plugin,
                settings,
                runtime,
            });
        }
        Ok(BackupCredentials(Payload {
            version: VERSION,
            accounts,
        }))
    }
}

fn valid_account(account: &str) -> bool {
    ch_protocol::common::is_valid_id(account) && !account.contains('\0')
}

/// Opaque bundled credentials. Only the explicit archive codec exposes their bytes.
pub struct BackupCredentials(Payload);

impl std::fmt::Debug for BackupCredentials {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("BackupCredentials")
            .finish_non_exhaustive()
    }
}

impl BackupCredentials {
    /// Archive readers can enforce this bound before allocating the member.
    pub const MAX_ENCODED_BYTES: usize = 2 * 1024 * 1024;

    /// Serialize the closed payload for an explicit archive member.
    pub fn encode(&self) -> Result<Vec<u8>, BackupCredentialsError> {
        let bytes = serde_json::to_vec(&self.0).map_err(|_| Invalid)?;
        if bytes.len() > Self::MAX_ENCODED_BYTES {
            return Err(Invalid);
        }
        Ok(bytes)
    }

    /// Decode against the exact accounts in the validated archive database.
    pub fn decode(
        bytes: &[u8],
        original: &BackupCredentialAccounts,
    ) -> Result<Self, BackupCredentialsError> {
        if bytes.len() > Self::MAX_ENCODED_BYTES {
            return Err(Invalid);
        }
        let payload: Payload = serde_json::from_slice(bytes).map_err(|_| Invalid)?;
        let bundle = Self(payload);
        bundle.check_accounts(original)?;
        Ok(bundle)
    }

    fn check_accounts(
        &self,
        original: &BackupCredentialAccounts,
    ) -> Result<(), BackupCredentialsError> {
        if self.0.version != VERSION || self.0.accounts.len() != original.0.len() {
            return Err(Invalid);
        }
        let mut value_bytes = 0;
        for (credentials, (account_id, plugin)) in self.0.accounts.iter().zip(&original.0) {
            if credentials.account_id != *account_id || credentials.plugin != *plugin {
                return Err(Invalid);
            }
            value_bytes += credentials.settings.checked_len(*plugin)?;
            value_bytes += credentials.runtime.checked_len(*plugin)?;
            if value_bytes > MAX_TOTAL_VALUE_BYTES {
                return Err(Invalid);
            }
        }
        Ok(())
    }

    #[cfg(all(target_os = "linux", any(feature = "keyring", test)))]
    pub(super) fn restore_entries(
        self,
        original: &BackupCredentialAccounts,
    ) -> Result<BTreeMap<String, Option<String>>, BackupCredentialsError> {
        self.check_accounts(original)?;
        let mut entries = BTreeMap::new();
        for account in self.0.accounts {
            let runtime = account.plugin.id();
            let settings = crate::runtime::settings_secret_namespace(runtime);
            for (namespace, values) in [
                (settings.as_str(), account.settings),
                (runtime, account.runtime),
            ] {
                let user = super::account_user(namespace, &account.account_id);
                entries.insert(user, values.into_keyring()?);
            }
        }
        Ok(entries)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Payload {
    version: u8,
    accounts: Vec<AccountCredentials>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct AccountCredentials {
    account_id: String,
    plugin: Plugin,
    settings: Values,
    runtime: Values,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Values {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    api_hash: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    proxy_username: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    proxy_password: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    proxy: Option<String>,
}

fn present<'de, D: Deserializer<'de>>(input: D) -> Result<Option<String>, D::Error> {
    String::deserialize(input).map(Some)
}

impl Values {
    #[cfg(all(target_os = "linux", any(feature = "keyring", test)))]
    fn into_keyring(self) -> Result<Option<String>, BackupCredentialsError> {
        if [
            &self.api_hash,
            &self.proxy_username,
            &self.proxy_password,
            &self.proxy,
        ]
        .into_iter()
        .all(Option::is_none)
        {
            return Ok(None);
        }
        serde_json::to_string(&self).map(Some).map_err(|_| Invalid)
    }

    pub(super) fn from_keyring(encoded: Option<&str>) -> Result<Self, BackupCredentialsError> {
        match encoded {
            None => Ok(Self::default()),
            Some(value) if value.len() <= MAX_KEYRING_BYTES => {
                serde_json::from_str(value).map_err(|_| Invalid)
            }
            Some(_) => Err(Invalid),
        }
    }

    pub(crate) fn from_memory(
        entries: Option<&BTreeMap<String, String>>,
    ) -> Result<Self, BackupCredentialsError> {
        let mut values = Self::default();
        for (key, value) in entries.into_iter().flatten() {
            if value.len() > MAX_VALUE_BYTES {
                return Err(Invalid);
            }
            let target = match key.as_str() {
                "api_hash" => &mut values.api_hash,
                "proxy_username" => &mut values.proxy_username,
                "proxy_password" => &mut values.proxy_password,
                "proxy" => &mut values.proxy,
                _ => return Err(Invalid),
            };
            *target = Some(value.clone());
        }
        Ok(values)
    }

    fn checked_len(&self, plugin: Plugin) -> Result<usize, BackupCredentialsError> {
        let telegram = [&self.api_hash, &self.proxy_username, &self.proxy_password];
        let allowed: &[&Option<String>] = match plugin {
            Plugin::Telegram if self.proxy.is_none() => &telegram,
            Plugin::Max if telegram.iter().all(|value| value.is_none()) => &[&self.proxy],
            _ => return Err(Invalid),
        };
        allowed.iter().try_fold(0, |total, value| {
            let size = value.as_ref().map_or(0, String::len);
            if size > MAX_VALUE_BYTES {
                return Err(Invalid);
            }
            Ok(total + size)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::{MemorySecretStore, SecretStore};

    fn account_database(entries: &[(&str, &str)]) -> Connection {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE account (account_id TEXT PRIMARY KEY, plugin_id TEXT)")
            .unwrap();
        for (account, plugin) in entries {
            db.execute("INSERT INTO account VALUES (?1, ?2)", [account, plugin])
                .unwrap();
        }
        db
    }

    #[tokio::test]
    async fn memory_capture_preserves_both_namespaces_for_exact_selected_accounts() {
        let db = account_database(&[("a:%", "telegram"), ("b", "max"), ("c", "third-party")]);
        let store = MemorySecretStore::new();
        for (namespace, account, key, value) in [
            ("telegram/settings", "a:%", "api_hash", "fixture-setting"),
            ("telegram", "a:%", "api_hash", "fixture-runtime"),
            ("max/settings", "b", "proxy", "fixture-configured-proxy"),
            ("max", "b", "proxy", "fixture-runtime-proxy"),
            ("telegram", "a:%25", "api_hash", "different-account"),
            ("telegram", "b", "api_hash", "different-plugin"),
            ("third-party", "c", "api_hash", "different-namespace"),
        ] {
            store.set(namespace, account, key, value).await.unwrap();
        }
        let accounts = || BackupCredentialAccounts::from_database(&db).unwrap();
        let bundle = store.capture_backup_credentials(accounts()).await.unwrap();
        assert!(!format!("{store:?} {bundle:?}").contains("fixture-"));
        let encoded = bundle.encode().unwrap();
        let wire: serde_json::Value = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(
            wire,
            serde_json::json!({
                "version": 1,
                "accounts": [
                    {"account_id": "a:%", "plugin": "telegram",
                     "settings": {"api_hash": "fixture-setting"}, "runtime": {"api_hash": "fixture-runtime"}},
                    {"account_id": "b", "plugin": "max",
                     "settings": {"proxy": "fixture-configured-proxy"}, "runtime": {"proxy": "fixture-runtime-proxy"}}
                ]
            })
        );
        assert_eq!(
            BackupCredentials::decode(&encoded, &accounts())
                .unwrap()
                .encode()
                .unwrap(),
            encoded
        );
        let substitute = account_database(&[("a:%", "max"), ("b", "telegram")]);
        assert_eq!(
            BackupCredentials::decode(
                &encoded,
                &BackupCredentialAccounts::from_database(&substitute).unwrap()
            )
            .unwrap_err(),
            Invalid
        );
    }

    #[tokio::test]
    async fn codec_rejects_unknown_duplicate_foreign_and_oversized_values() {
        let db = account_database(&[("a", "telegram")]);
        let accounts = || BackupCredentialAccounts::from_database(&db).unwrap();
        let invalid = [
            r#"{"version":1,"accounts":[{"account_id":"a","plugin":"telegram","runtime":{"api_hash":"one","api_hash":"two"},"settings":{}}]}"#,
            r#"{"version":1,"accounts":[{"account_id":"a","plugin":"telegram","runtime":{"api_hash":null},"settings":{}}]}"#,
            r#"{"version":1,"accounts":[{"account_id":"a","plugin":"telegram","runtime":{"unexpected":"fixture-redaction"},"settings":{}}]}"#,
            r#"{"version":1,"accounts":[{"account_id":"a","plugin":"telegram","runtime":{"proxy":"other-platform"},"settings":{}}]}"#,
            r#"{"version":1,"accounts":[{"account_id":"other","plugin":"telegram","runtime":{},"settings":{}}]}"#,
            r#"{"version":1,"accounts":[]}"#,
            r#"{"version":2,"accounts":[{"account_id":"a","plugin":"telegram","runtime":{},"settings":{}}]}"#,
        ];
        for raw in invalid {
            let error = BackupCredentials::decode(raw.as_bytes(), &accounts()).unwrap_err();
            assert_eq!(error, Invalid);
            assert!(!format!("{error} {error:?}").contains("fixture-redaction"));
        }
        let store = MemorySecretStore::new();
        let too_large = "x".repeat(MAX_VALUE_BYTES + 1);
        store
            .set("telegram", "a", "api_hash", &too_large)
            .await
            .unwrap();
        assert_eq!(
            store
                .capture_backup_credentials(accounts())
                .await
                .unwrap_err(),
            Invalid
        );
        assert_eq!(
            BackupCredentials::decode(
                &vec![b' '; BackupCredentials::MAX_ENCODED_BYTES + 1],
                &accounts()
            )
            .unwrap_err(),
            Invalid
        );
    }

    #[tokio::test]
    async fn capture_and_decode_bound_the_total_secret_bytes() {
        let db = account_database(&[]);
        let store = MemorySecretStore::new();
        let value = "x".repeat(MAX_VALUE_BYTES);
        let mut rows = Vec::new();
        for index in 0..=(MAX_TOTAL_VALUE_BYTES / MAX_VALUE_BYTES) {
            let account = format!("{index:02}");
            db.execute("INSERT INTO account VALUES (?1,'max')", [&account])
                .unwrap();
            store.set("max", &account, "proxy", &value).await.unwrap();
            rows.push(serde_json::json!({
                "account_id": account,
                "plugin": "max",
                "settings": {},
                "runtime": { "proxy": value },
            }));
        }
        let accounts = || BackupCredentialAccounts::from_database(&db).unwrap();
        assert_eq!(
            store
                .capture_backup_credentials(accounts())
                .await
                .unwrap_err(),
            Invalid
        );
        let payload =
            serde_json::to_vec(&serde_json::json!({ "version": 1, "accounts": rows })).unwrap();
        assert!(payload.len() < BackupCredentials::MAX_ENCODED_BYTES);
        assert_eq!(
            BackupCredentials::decode(&payload, &accounts()).unwrap_err(),
            Invalid
        );
    }

    #[test]
    fn account_query_rejects_out_of_bounds_id_and_account_count() {
        let db = account_database(&[("bad\0id", "max")]);
        assert!(matches!(
            BackupCredentialAccounts::from_database(&db),
            Err(Invalid)
        ));
        let overlong = "x".repeat(ch_protocol::common::MAX_ID_BYTES + 1);
        let db = account_database(&[(&overlong, "telegram")]);
        assert!(matches!(
            BackupCredentialAccounts::from_database(&db),
            Err(Invalid)
        ));
        let db = account_database(&[]);
        for index in 0..=MAX_ACCOUNTS {
            db.execute("INSERT INTO account VALUES (?1,'max')", [index.to_string()])
                .unwrap();
        }
        assert!(matches!(
            BackupCredentialAccounts::from_database(&db),
            Err(Invalid)
        ));
    }
}
