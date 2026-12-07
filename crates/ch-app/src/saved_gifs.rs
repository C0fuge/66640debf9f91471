//! Account-scoped saved GIF catalogs and explicit previews.
use super::{
    Life, Service,
    sticker_favorites::{Flight, Original, Scope, token},
};
use crate::{
    cached_media::{SavedGifTarget, valid_token},
    wire::{Failure, Result},
};
use ch_protocol::{
    common::is_valid_id,
    methods::{GifParams, GifsListParams, GifsResult, PathResult},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use tokio::time::Instant;

const ROWS: u32 = 100;
const CONTEXTS: usize = 128;
const TTL: Duration = Duration::from_secs(300);
const DEADLINE: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Mode {
    Thumbnail,
    Clip,
}

impl Mode {
    fn method(self) -> &'static str {
        match self {
            Self::Thumbnail => "gifs.thumb",
            Self::Clip => "gifs.clip",
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[derive(Serialize)]
struct Row {
    id: String,
    width: u64,
    height: u64,
    duration: u64,
    mime: &'static str,
}

fn project(raw: Value) -> Result<(Vec<Row>, BTreeSet<String>)> {
    if serde_json::to_vec(&raw)
        .map_err(|_| Failure::Internal)?
        .len()
        > 32 * 1024
    {
        return Err(Failure::Unsupported);
    }
    let result: GifsResult = serde_json::from_value(raw).map_err(|_| Failure::Unsupported)?;
    if result.next_cursor.is_some() || result.gifs.len() > ROWS as usize {
        return Err(Failure::Unsupported);
    }
    let mut ids = BTreeSet::new();
    let mut rows = Vec::with_capacity(result.gifs.len());
    for gif in result.gifs {
        let width = gif
            .width
            .filter(|n| (1..=4096).contains(n))
            .ok_or(Failure::Unsupported)?;
        let height = gif
            .height
            .filter(|n| (1..=4096).contains(n))
            .ok_or(Failure::Unsupported)?;
        let duration = gif
            .duration
            .filter(|n| *n <= 3600)
            .ok_or(Failure::Unsupported)?;
        if gif.mime.as_deref() != Some("video/mp4")
            || !valid_token(&gif.id)
            || !ids.insert(gif.id.clone())
        {
            return Err(Failure::Unsupported);
        }
        rows.push(Row {
            id: gif.id,
            width,
            height,
            duration,
            mime: "video/mp4",
        });
    }
    Ok((rows, ids))
}

struct Proof {
    original: Original,
    context: String,
    issued: BTreeSet<String>,
    expires: Instant,
}

#[derive(Default)]
pub(super) struct Contexts {
    entries: BTreeMap<String, Arc<Proof>>,
    busy: BTreeSet<String>,
}

impl Contexts {
    fn prune(&mut self) {
        self.entries.retain(|_, proof| {
            let original = &proof.original;
            !original.owner.is_revoked()
                && !original.flight.run.is_cancelled()
                && !original.scope.revoke.is_cancelled()
                && (proof.expires > Instant::now() || Arc::strong_count(proof) > 1)
        });
    }

    pub(super) fn close(&mut self) {
        for proof in self.entries.values() {
            proof.original.scope.revoke.cancel();
        }
        self.entries.clear();
    }
}

struct Busy {
    contexts: Arc<Mutex<Contexts>>,
    account: String,
}

impl Drop for Busy {
    fn drop(&mut self) {
        lock(&self.contexts).busy.remove(&self.account);
    }
}

enum Operation {
    List {
        flight: Flight,
        scope: Arc<Scope>,
    },
    Open {
        proof: Arc<Proof>,
        id: String,
        mode: Mode,
    },
}

pub(super) struct Job {
    operation: Operation,
    deadline: Instant,
    busy: Option<Busy>,
}

impl Job {
    fn new(operation: Operation) -> Self {
        Self {
            operation,
            deadline: Instant::now() + DEADLINE,
            busy: None,
        }
    }

    pub(super) fn opens_media(&self) -> bool {
        matches!(self.operation, Operation::Open { .. })
    }

    pub(super) fn admit(mut self, service: &Service) -> Result<Self> {
        let mut contexts = lock(&service.saved_gifs);
        contexts.prune();
        let account = match &self.operation {
            Operation::List { flight, scope } => {
                flight.control(service)?;
                if scope.revoke.is_cancelled() || contexts.busy.contains(&flight.account) {
                    return Err(Failure::Conflict);
                }
                if let Some(old) = contexts.entries.remove(&flight.account) {
                    old.original.scope.revoke.cancel();
                } else if contexts.entries.len() >= CONTEXTS {
                    return Err(Failure::Conflict);
                }
                &flight.account
            }
            Operation::Open { proof, .. } => {
                proof.original.current(service)?;
                if proof.expires <= Instant::now() {
                    return Err(Failure::Conflict);
                }
                &proof.original.flight.account
            }
        };
        if !contexts.busy.insert(account.clone()) {
            return Err(Failure::Conflict);
        }
        self.busy = Some(Busy {
            contexts: service.saved_gifs.clone(),
            account: account.clone(),
        });
        drop(contexts);
        Ok(self)
    }
}

fn live(original: &Original, service: &Service, deadline: Instant) -> Result<()> {
    original.current(service)?;
    if Instant::now() >= deadline {
        return Err(Failure::Conflict);
    }
    Ok(())
}

impl Service {
    pub(crate) async fn list_saved_gifs(self: &Arc<Self>, account: String) -> Result<Value> {
        if !is_valid_id(&account) {
            return Err(Failure::Invalid);
        }
        let flight = Flight::capture(self, &account)?;
        if flight.me.is_none() {
            return Err(Failure::Unavailable);
        }
        flight.require("gifs.list", &json!({"account_id":account,"limit":ROWS}))?;
        let revoke = self
            .core
            .host()
            .connected_account_token(&flight.plugin, &account)
            .ok_or(Failure::Unavailable)?;
        let scope = Arc::new(Scope { revoke });
        self.admit(super::Job::SavedGifs(Box::new(Job::new(Operation::List {
            flight,
            scope,
        }))))
        .await
    }

    pub(crate) async fn open_saved_gif(
        self: &Arc<Self>,
        account: String,
        context: String,
        id: String,
        mode: Mode,
    ) -> Result<Value> {
        if !is_valid_id(&account) || !valid_token(&context) || !valid_token(&id) {
            return Err(Failure::Invalid);
        }
        let proof = {
            let mut contexts = lock(&self.saved_gifs);
            contexts.prune();
            contexts
                .entries
                .get(&account)
                .filter(|proof| proof.context == context && proof.expires > Instant::now())
                .cloned()
                .ok_or(Failure::Conflict)?
        };
        if !proof.issued.contains(&id) {
            return Err(Failure::Invalid);
        }
        self.admit(super::Job::SavedGifs(Box::new(Job::new(Operation::Open {
            proof,
            id,
            mode,
        }))))
        .await
    }

    async fn saved_gifs_call(
        &self,
        original: &Original,
        method: &'static str,
        params: Value,
        deadline: Instant,
    ) -> Result<Value> {
        live(original, self, deadline)?;
        original.flight.require(method, &params)?;
        let cancel = original.scope.revoke.child_token();
        let revoke = original.owner.revocation();
        let call = self.core.host().call_raw(
            &original.flight.plugin,
            method,
            params,
            Some(cancel.clone()),
        );
        tokio::pin!(call);
        let result = tokio::select! {
            biased;
            _ = self.stop.cancelled() => { cancel.cancel(); call.as_mut().await },
            _ = original.flight.run.cancelled() => { cancel.cancel(); call.as_mut().await },
            _ = revoke.cancelled() => { cancel.cancel(); call.as_mut().await },
            _ = tokio::time::sleep_until(deadline) => { cancel.cancel(); call.as_mut().await },
            result = call.as_mut() => result,
        };
        live(original, self, deadline)?;
        result.map_err(|error| Failure::from(&error))
    }

    pub(super) async fn saved_gifs_work(
        self: &Arc<Self>,
        job: Job,
        life: Arc<Life>,
    ) -> Result<Value> {
        let _busy = job.busy;
        let deadline = job.deadline;
        match job.operation {
            Operation::List { flight, scope } => {
                self.saved_gifs_list_work(flight, scope, deadline, life)
                    .await
            }
            Operation::Open { proof, id, mode } => {
                self.saved_gifs_open_work(proof, id, mode, deadline, life)
                    .await
            }
        }
    }

    async fn saved_gifs_list_work(
        self: &Arc<Self>,
        flight: Flight,
        scope: Arc<Scope>,
        deadline: Instant,
        life: Arc<Life>,
    ) -> Result<Value> {
        flight.control(self)?;
        if scope.revoke.is_cancelled() {
            return Err(Failure::Conflict);
        }
        let owner = self
            .core
            .accounts()
            .storage_observation_for(&flight.account)
            .await?;
        if owner.owner().plugin_id != flight.plugin {
            return Err(Failure::Conflict);
        }
        let original = Original {
            owner,
            flight,
            scope,
        };
        let binding = self
            .core
            .accounts()
            .storage_binding_for_observation(&original.owner)
            .await?;
        let params = serde_json::to_value(GifsListParams {
            account_id: original.flight.account.clone(),
            limit: Some(ROWS),
        })
        .map_err(|_| Failure::Internal)?;
        let raw = self
            .saved_gifs_call(&original, "gifs.list", params, deadline)
            .await?;
        let (gifs, issued) = project(raw)?;
        let context = token().ok_or(Failure::Internal)?;
        let value = json!({"context":context,"gifs":gifs});
        let check = original.clone();
        let service = self.clone();
        self.read("saved_gifs_list", life, binding, move |_| {
            live(&check, &service, deadline)
        })
        .await?;
        let mut contexts = lock(&self.saved_gifs);
        contexts.prune();
        live(&original, self, deadline)?;
        if contexts.entries.len() >= CONTEXTS {
            return Err(Failure::Conflict);
        }
        contexts.entries.insert(
            original.flight.account.clone(),
            Arc::new(Proof {
                original,
                context,
                issued,
                expires: Instant::now() + TTL,
            }),
        );
        Ok(value)
    }

    async fn saved_gifs_open_work(
        self: &Arc<Self>,
        proof: Arc<Proof>,
        id: String,
        mode: Mode,
        deadline: Instant,
        life: Arc<Life>,
    ) -> Result<Value> {
        let deadline = deadline.min(proof.expires);
        let original = &proof.original;
        live(original, self, deadline)?;
        let binding = self
            .core
            .accounts()
            .storage_binding_for_observation(&original.owner)
            .await?;
        let params = serde_json::to_value(GifParams {
            account_id: original.flight.account.clone(),
            gif_id: id,
        })
        .map_err(|_| Failure::Internal)?;
        let raw = self
            .saved_gifs_call(original, mode.method(), params, deadline)
            .await?;
        if serde_json::to_vec(&raw)
            .map_err(|_| Failure::Internal)?
            .len()
            > 16 * 1024
        {
            return Err(Failure::Unsupported);
        }
        let response: PathResult = serde_json::from_value(raw).map_err(|_| Failure::Unsupported)?;
        let path = response
            .path
            .filter(|path| !path.is_empty() && path.len() <= 8192)
            .ok_or(Failure::Missing)?;
        let service = Arc::downgrade(self);
        let held = proof.clone();
        let target = SavedGifTarget {
            owner: original.owner.clone(),
            run: original.flight.run.clone(),
            scope: original.scope.revoke.clone(),
            mode,
            check: Arc::new(move || {
                let service = service.upgrade().ok_or(Failure::Unavailable)?;
                held.original.current(&service)
            }),
            admission: Arc::new(move || {
                if Instant::now() < deadline {
                    Ok(())
                } else {
                    Err(Failure::Conflict)
                }
            }),
        };
        drop(binding);
        let descriptor = self
            .viewer
            .open_saved_gif_media(target, PathBuf::from(path), life)
            .await?;
        if let Err(error) = live(original, self, deadline) {
            if let Some(id) = descriptor["sessionId"].as_str() {
                let _ = self.viewer.close_session(id);
            }
            return Err(error);
        }
        Ok(descriptor)
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "saved_gifs_tests.rs"]
mod tests;
