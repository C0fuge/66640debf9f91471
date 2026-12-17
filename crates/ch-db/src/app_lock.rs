//! Shared validation for the local version-one App Lock verifier.

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

/// Private App Lock setting used by the desktop and database sanitization.
pub const KEY: &str = "app.lock.v1";
/// PBKDF2-HMAC-SHA-256 work factor for this verifier version.
pub const ROUNDS: u32 = 600_000;
pub(crate) const MAX_BYTES: usize = 2048;

/// Whether the stored timeout is one of the supported App Lock choices.
pub fn valid_idle(seconds: u64) -> bool {
    matches!(seconds, 0 | 60 | 300 | 900 | 3600 | 18000)
}

/// The private App Lock record. The passcode itself is never stored.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Stored {
    /// Record format and KDF version.
    pub version: u8,
    /// PBKDF2 iteration count.
    pub rounds: u32,
    /// Per-verifier random salt.
    pub salt: [u8; 16],
    /// Derived PBKDF2 result.
    pub verifier: [u8; 32],
    /// Auto-lock inactivity timeout.
    pub idle_seconds: u64,
    /// Consecutive incorrect unlock attempts.
    pub failures: u32,
    /// Earliest retry time, in Unix seconds.
    pub retry_until: u64,
}

fn invalid() -> crate::Error {
    crate::Error::Invalid("invalid app lock verifier".into())
}

impl Stored {
    fn decode(bytes: &[u8]) -> crate::Result<Self> {
        if bytes.len() >= MAX_BYTES {
            return Err(invalid());
        }
        let record: Self = serde_json::from_slice(bytes).map_err(|_| invalid())?;
        if record.version != 1
            || record.rounds != ROUNDS
            || !valid_idle(record.idle_seconds)
            || record.failures > 5
        {
            return Err(invalid());
        }
        Ok(record)
    }

    /// Read and validate at most one bounded record on the actual SQLite connection.
    pub fn read(database: &Connection) -> crate::Result<Option<Self>> {
        let raw: Option<Option<String>> = database
            .query_row(
                "SELECT CASE WHEN typeof(value_json)='text'
                AND length(CAST(value_json AS BLOB)) < ?2 THEN value_json END
             FROM main.settings WHERE key=?1 COLLATE BINARY",
                rusqlite::params![KEY, MAX_BYTES as i64],
                |row| row.get(0),
            )
            .optional()?;
        raw.map(|raw| Self::decode(raw.ok_or_else(invalid)?.as_bytes()))
            .transpose()
    }
}

/// A verified version-one verifier with its transient retry state cleared.
#[cfg(target_os = "linux")]
#[derive(PartialEq, Eq)]
pub struct ArchivedAppLock(Stored);

#[cfg(target_os = "linux")]
impl ArchivedAppLock {
    /// Capture the validated verifier from the archived database observation.
    pub fn capture(database: &Connection) -> crate::Result<Option<Self>> {
        Ok(Stored::read(database)?.map(|mut record| {
            record.failures = 0;
            record.retry_until = 0;
            Self(record)
        }))
    }

    /// Verify the same KDF record and policy, independent of failure counters.
    pub fn matches(&self, database: &Connection) -> crate::Result<bool> {
        Ok(Self::capture(database)?.as_ref() == Some(self))
    }

    pub(crate) fn encode(&self) -> crate::Result<zeroize::Zeroizing<Vec<u8>>> {
        Ok(zeroize::Zeroizing::new(serde_json::to_vec(&self.0)?))
    }

    pub(crate) fn decode(bytes: &[u8]) -> crate::Result<Self> {
        let record = Self(Stored::decode(bytes)?);
        if record.0.failures != 0
            || record.0.retry_until != 0
            || record.encode()?.as_slice() != bytes
        {
            return Err(invalid());
        }
        Ok(record)
    }

    pub(crate) fn restore(&self, database: &Connection) -> crate::Result<()> {
        crate::set_setting(database, KEY, &self.0)
    }
}
