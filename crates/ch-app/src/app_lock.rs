//! Local renderer lock. This never pauses Core, ingest, outbox, or sync.
//! Only a versioned salted PBKDF2 verifier is stored; wire secrets have no Debug.
use crate::{
    App, cached_media,
    events::Invalidation,
    wire::{Failure, Result},
};
use ch_db::{Db, rusqlite::OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use subtle::ConstantTimeEq;
use tokio::sync::{RwLock, RwLockReadGuard, Semaphore, broadcast};
use tokio_util::sync::CancellationToken;
use zeroize::{Zeroize, Zeroizing};

const KEY: &str = "app.lock.v1";
const ROUNDS: u32 = 600_000;
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn valid_idle(seconds: u64) -> bool {
    matches!(seconds, 0 | 60 | 300 | 900 | 3600 | 18000)
}
fn valid_passcode(value: &str) -> bool {
    (4..=256).contains(&value.len())
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Stored {
    version: u8,
    rounds: u32,
    salt: [u8; 16],
    verifier: [u8; 32],
    idle_seconds: u64,
    failures: u32,
    retry_until: u64,
}
struct State {
    stored: Option<Stored>,
    last_activity: Instant,
    last_activity_wall: u64,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct View {
    configured: bool,
    locked: bool,
    idle_seconds: u64,
    retry_after_ms: u64,
}
pub(crate) struct Service {
    state: Mutex<State>,
    locked: AtomicBool,
    // Private requests keep a shared lease through completion. Lock/configure
    // exclude them; new requests are refused as soon as lock is requested.
    gate: RwLock<()>,
    controls: Semaphore,
    db: Arc<Mutex<Db>>,
    changes: broadcast::Sender<Invalidation>,
    media: Arc<cached_media::Service>,
    #[cfg(target_os = "linux")]
    notifications: crate::NotificationSuppression,
    #[cfg(target_os = "linux")]
    native_file_drop: Arc<crate::native_file_drop::NativeDrops>,
}
impl Service {
    pub(crate) fn new(
        db: Arc<Mutex<Db>>,
        changes: broadcast::Sender<Invalidation>,
        media: Arc<cached_media::Service>,
        stop: CancellationToken,
        #[cfg(target_os = "linux")] notifications: crate::NotificationSuppression,
        #[cfg(target_os = "linux")] native_file_drop: Arc<crate::native_file_drop::NativeDrops>,
    ) -> Result<Arc<Self>> {
        let stored = {
            let db = db.lock().map_err(|_| Failure::Internal)?;
            let raw: Option<Option<String>> = db.conn().query_row(
                "SELECT CASE WHEN length(CAST(value_json AS BLOB)) < 2048 THEN value_json END FROM settings WHERE key=?1",
                [KEY], |row| row.get(0)).optional().map_err(ch_db::Error::from)?;
            match raw {
                None => None,
                Some(Some(raw)) => {
                    let value: Stored =
                        serde_json::from_str(&raw).map_err(|_| Failure::Unavailable)?;
                    if value.version != 1
                        || value.rounds != ROUNDS
                        || !valid_idle(value.idle_seconds)
                        || value.failures > 5
                    {
                        return Err(Failure::Unavailable);
                    }
                    Some(value)
                }
                Some(None) => return Err(Failure::Unavailable),
            }
        };
        #[cfg(target_os = "linux")]
        notifications.set_suppressed(stored.is_some());
        let service = Arc::new(Self {
            locked: AtomicBool::new(stored.is_some()),
            state: Mutex::new(State {
                stored,
                last_activity: Instant::now(),
                last_activity_wall: now(),
            }),
            gate: RwLock::new(()),
            controls: Semaphore::new(1),
            db,
            changes,
            media,
            #[cfg(target_os = "linux")]
            notifications,
            #[cfg(target_os = "linux")]
            native_file_drop,
        });
        let weak = Arc::downgrade(&service);
        tokio::spawn(async move {
            loop {
                tokio::select! { _ = stop.cancelled() => break, _ = tokio::time::sleep(Duration::from_secs(1)) => {} }
                let Some(service) = weak.upgrade() else {
                    break;
                };
                if service.expired() {
                    service.lock().await;
                }
            }
        });
        Ok(service)
    }
    fn expired(&self) -> bool {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        !self.is_locked()
            && state.stored.as_ref().is_some_and(|s| {
                s.idle_seconds != 0
                    && (state.last_activity.elapsed() >= Duration::from_secs(s.idle_seconds)
                        || now().saturating_sub(state.last_activity_wall) >= s.idle_seconds)
            })
    }
    pub(crate) fn is_locked(&self) -> bool {
        self.locked.load(Ordering::Acquire)
    }
    fn set_locked(&self, value: bool) {
        #[cfg(target_os = "linux")]
        if value { self.notifications.set_suppressed(true); }
        self.locked.store(value, Ordering::Release);
        #[cfg(target_os = "linux")]
        if value { self.native_file_drop.clear(false); }
        #[cfg(target_os = "linux")]
        if !value { self.notifications.set_suppressed(false); }
    }
    fn changed(&self) {
        let _ = self.changes.send(Invalidation::AppLockChanged);
    }
    pub(crate) async fn access(&self) -> Result<RwLockReadGuard<'_, ()>> {
        if self.expired() {
            self.lock().await;
        }
        if self.is_locked() {
            return Err(Failure::Locked);
        }
        let guard = self.gate.read().await;
        if self.is_locked() {
            return Err(Failure::Locked);
        }
        Ok(guard)
    }
    #[cfg(target_os = "linux")]
    pub(crate) fn try_access(&self) -> Result<RwLockReadGuard<'_, ()>> {
        let guard = self.gate.try_read().map_err(|_| Failure::Locked)?;
        if self.is_locked() || self.expired() {
            return Err(Failure::Locked);
        }
        Ok(guard)
    }
    async fn lock(&self) {
        let configured = self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .stored
            .is_some();
        if !configured {
            return;
        }
        self.set_locked(true);
        // Close the renderer immediately; drain already admitted requests before
        // acknowledging explicit lock. Existing media tokens never revive.
        self.changed();
        let _gate = self.gate.write().await;
        self.set_locked(true);
        self.changed();
        self.media.invalidate_all();
        if self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .stored
            .is_none()
        {
            self.set_locked(false);
            self.changed();
        }
    }
    fn view(&self) -> Value {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let stored = state.stored.as_ref();
        json!(View {
            configured: stored.is_some(),
            locked: self.is_locked(),
            idle_seconds: stored.map_or(0, |s| s.idle_seconds),
            retry_after_ms: stored.map_or(0, |s| s
                .retry_until
                .saturating_sub(now())
                .saturating_mul(1000))
        })
    }
    async fn persist(&self, value: Option<Stored>) -> Result<()> {
        let db = self.db.clone();
        tokio::task::spawn_blocking(move || {
            let db = db.lock().map_err(|_| Failure::Internal)?;
            if let Some(value) = value {
                ch_db::set_setting(db.conn(), KEY, &value)?;
            } else {
                ch_db::delete_setting(db.conn(), KEY)?;
            }
            Ok(())
        })
        .await
        .map_err(|_| Failure::Internal)?
    }
    async fn verify(&self, passcode: Secret) -> Result<bool> {
        let stored = self
            .state
            .lock()
            .map_err(|_| Failure::Internal)?
            .stored
            .clone()
            .ok_or(Failure::Invalid)?;
        if stored.retry_until > now() {
            return Ok(false);
        }
        let candidate = stored.clone();
        let valid = tokio::task::spawn_blocking(move || {
            let mut derived = Zeroizing::new([0u8; 32]);
            pbkdf2::pbkdf2_hmac::<sha2::Sha256>(
                passcode.as_bytes(),
                &candidate.salt,
                ROUNDS,
                derived.as_mut(),
            );
            bool::from(derived[..].ct_eq(&candidate.verifier))
        })
        .await
        .map_err(|_| Failure::Internal)?;
        let mut updated = stored;
        if valid {
            updated.failures = 0;
            updated.retry_until = 0;
        } else {
            updated.failures = (updated.failures + 1).min(5);
            updated.retry_until = now()
                + if updated.failures == 5 {
                    300
                } else {
                    1 << updated.failures
                };
        }
        // Persist attempts before answering, so restarting cannot reset the limit.
        self.persist(Some(updated.clone())).await?;
        self.state.lock().map_err(|_| Failure::Internal)?.stored = Some(updated);
        Ok(valid)
    }
    async fn control(&self, request: Control) -> Result<Value> {
        // Explicit lock cannot be refused by a busy KDF/configuration slot.
        if matches!(&request, Control::LockApp {}) {
            self.lock().await;
            return Ok(self.view());
        }
        // Safe status/activity calls remain available during a bounded KDF job.
        if matches!(
            &request,
            Control::GetAppLock {} | Control::AppLockActivity {}
        ) {
            if self.expired() {
                self.lock().await;
            }
            if matches!(&request, Control::AppLockActivity {}) && !self.is_locked() {
                {
                    let mut state = self.state.lock().map_err(|_| Failure::Internal)?;
                    state.last_activity = Instant::now();
                    state.last_activity_wall = now();
                }
            }
            return Ok(self.view());
        }
        let _control = self.controls.try_acquire().map_err(|_| Failure::Conflict)?;
        if self.expired() {
            self.lock().await;
        }
        match request {
            Control::GetAppLock {} => {}
            Control::LockApp {} => self.lock().await,
            Control::AppLockActivity {} => {
                if !self.is_locked() {
                    {
                        let mut state = self.state.lock().map_err(|_| Failure::Internal)?;
                        state.last_activity = Instant::now();
                        state.last_activity_wall = now();
                    }
                }
            }
            Control::UnlockApp { passcode } => {
                if !valid_passcode(&passcode) {
                    return Err(Failure::Invalid);
                }
                let _gate = self.gate.write().await;
                if self.verify(passcode).await? {
                    {
                        let mut state = self.state.lock().map_err(|_| Failure::Internal)?;
                        state.last_activity = Instant::now();
                        state.last_activity_wall = now();
                    }
                    self.set_locked(false);
                    self.changed();
                }
            }
            Control::ConfigureAppLock {
                existing_passcode,
                passcode,
                idle_seconds,
            } => {
                let existing = existing_passcode;
                if !valid_idle(idle_seconds)
                    || passcode.as_ref().is_some_and(|p| !valid_passcode(p))
                    || existing.as_ref().is_some_and(|p| !valid_passcode(p))
                {
                    return Err(Failure::Invalid);
                }
                let _gate = self.gate.write().await;
                if self.is_locked() {
                    return Err(Failure::Locked);
                }
                let configured = self
                    .state
                    .lock()
                    .map_err(|_| Failure::Internal)?
                    .stored
                    .is_some();
                if configured && !self.verify(existing.ok_or(Failure::Invalid)?).await? {
                    return Err(Failure::Conflict);
                }
                let stored = if let Some(passcode) = passcode {
                    Some(
                        tokio::task::spawn_blocking(move || {
                            let mut salt = [0; 16];
                            getrandom::fill(&mut salt).map_err(|_| Failure::Internal)?;
                            let mut verifier = [0; 32];
                            pbkdf2::pbkdf2_hmac::<sha2::Sha256>(
                                passcode.as_bytes(),
                                &salt,
                                ROUNDS,
                                &mut verifier,
                            );
                            Ok::<_, Failure>(Stored {
                                version: 1,
                                rounds: ROUNDS,
                                salt,
                                verifier,
                                idle_seconds,
                                failures: 0,
                                retry_until: 0,
                            })
                        })
                        .await
                        .map_err(|_| Failure::Internal)??,
                    )
                } else {
                    None
                };
                self.persist(stored.clone()).await?;
                let mut state = self.state.lock().map_err(|_| Failure::Internal)?;
                state.stored = stored;
                state.last_activity = Instant::now();
                state.last_activity_wall = now();
                self.changed();
            }
        }
        Ok(self.view())
    }
}
// Every parsed secret, including fields parsed before a later wire error,
// is cleared on drop. Never derive Debug or Clone for this type.
struct Secret(Zeroizing<String>);
impl<'de> Deserialize<'de> for Secret {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        Ok(Self(Zeroizing::new(String::deserialize(deserializer)?)))
    }
}
impl std::ops::Deref for Secret {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}
fn scrub(value: &mut Value) {
    match value {
        Value::String(value) => value.zeroize(),
        Value::Array(values) => values.iter_mut().for_each(scrub),
        Value::Object(values) => values.values_mut().for_each(scrub),
        _ => {}
    }
}
// Deliberately separate from Request: no secret-bearing Debug/Clone projection.
#[derive(Deserialize)]
#[serde(
    tag = "method",
    content = "params",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Control {
    GetAppLock {},
    LockApp {},
    AppLockActivity {},
    UnlockApp {
        passcode: Secret,
    },
    ConfigureAppLock {
        #[serde(deserialize_with = "Option::deserialize")]
        existing_passcode: Option<Secret>,
        #[serde(deserialize_with = "Option::deserialize")]
        passcode: Option<Secret>,
        idle_seconds: u64,
    },
}
pub(crate) fn is_control(value: &Value) -> bool {
    matches!(
        value.get("method").and_then(Value::as_str),
        Some("getAppLock" | "lockApp" | "unlockApp" | "configureAppLock" | "appLockActivity")
    )
}
impl App {
    #[cfg(target_os = "linux")]
    pub fn can_capture_recording(&self) -> bool {
        !self.app_lock.expired()
            && !self.app_lock.is_locked()
            && !self.stop.is_cancelled()
            && !self.core.storage_failed()
    }

    pub(crate) async fn app_lock_request(&self, mut value: Value) -> Value {
        let request = Control::deserialize(&value);
        scrub(&mut value);
        let result = match request {
            Ok(request) => self.app_lock.control(request).await,
            Err(_) => Err(Failure::Invalid),
        };
        match result {
            Ok(value) => json!({"ok":true,"value":value}),
            Err(error) => error.reply(),
        }
    }
}

#[cfg(test)]
#[path = "app_lock_tests.rs"]
mod tests;
