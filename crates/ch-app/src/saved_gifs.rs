//! Account-scoped GIF catalogs, previews and one-use sends.
use super::{
    Life, Service,
    sticker_favorites::{Flight, Original, Scope, token},
};
use crate::{
    cached_media::{SavedGifTarget, valid_token},
    wire::{Failure, Result, Thread},
};
use ch_core::sticker_sends::Target;
use ch_protocol::{
    common::is_valid_id,
    dto::{Direction, MediaKind},
    methods::{
        GifParams, GifsListParams, GifsResult, GifsSearchParams, GifsSendParams, MessageResult,
        PathResult,
    },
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

fn project(raw: Value, search: bool) -> Result<(Vec<Row>, BTreeSet<String>, Option<String>)> {
    if serde_json::to_vec(&raw)
        .map_err(|_| Failure::Internal)?
        .len()
        > 32 * 1024
    {
        return Err(Failure::Unsupported);
    }
    let result: GifsResult = serde_json::from_value(raw).map_err(|_| Failure::Unsupported)?;
    if result
        .next_cursor
        .as_deref()
        .is_some_and(|cursor| !search || !valid_token(cursor))
        || result.gifs.len() > ROWS as usize
    {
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
    Ok((rows, ids, result.next_cursor))
}

struct Proof {
    original: Original,
    context: String,
    issued: BTreeSet<String>,
    expires: Instant,
    next: Option<(String, String)>,
    target: Option<(Thread, Target)>,
}

struct Search {
    query: String,
    cursor: Option<String>,
}

fn valid_thread(thread: &Thread, account: &str) -> bool {
    thread.account_id == account
        && is_valid_id(&thread.chat_id)
        && thread.topic_id.as_deref().is_none_or(is_valid_id)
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

struct ConsumedScope(Arc<Scope>);

impl Drop for ConsumedScope {
    fn drop(&mut self) {
        self.0.revoke.cancel();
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
        search: Option<Search>,
        target: Option<Thread>,
        previous: Option<Arc<Proof>>,
    },
    Send {
        proof: Arc<Proof>,
        id: String,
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
            Operation::List {
                flight,
                scope,
                previous,
                ..
            } => {
                flight.control(service)?;
                if scope.revoke.is_cancelled() || contexts.busy.contains(&flight.account) {
                    return Err(Failure::Conflict);
                }
                if let Some(previous) = previous
                    && contexts
                        .entries
                        .get(&flight.account)
                        .is_none_or(|current| !Arc::ptr_eq(previous, current))
                {
                    return Err(Failure::Conflict);
                }
                if let Some(old) = contexts.entries.remove(&flight.account) {
                    old.original.scope.revoke.cancel();
                } else if contexts.entries.len() >= CONTEXTS {
                    return Err(Failure::Conflict);
                }
                &flight.account
            }
            Operation::Open { proof, .. } | Operation::Send { proof, .. } => {
                proof.original.current(service)?;
                if proof.expires <= Instant::now()
                    || contexts
                        .entries
                        .get(&proof.original.flight.account)
                        .is_none_or(|current| !Arc::ptr_eq(proof, current))
                {
                    return Err(Failure::Conflict);
                }
                &proof.original.flight.account
            }
        };
        if !contexts.busy.insert(account.clone()) {
            return Err(Failure::Conflict);
        }
        // Consumed before dispatch. A caller that loses the reply cannot replay it.
        if matches!(self.operation, Operation::Send { .. }) {
            contexts.entries.remove(account);
        }
        self.busy = Some(Busy {
            contexts: service.saved_gifs.clone(),
            account: account.clone(),
        });
        drop(contexts);
        Ok(self)
    }
}

pub(super) fn live(original: &Original, service: &Service, deadline: Instant) -> Result<()> {
    original.current(service)?;
    if Instant::now() >= deadline {
        return Err(Failure::Conflict);
    }
    Ok(())
}

impl Service {
    pub(crate) async fn list_saved_gifs(self: &Arc<Self>, account: String) -> Result<Value> {
        self.gif_catalog(account, None, None).await
    }

    pub(crate) async fn list_thread_gifs(self: &Arc<Self>, thread: Thread) -> Result<Value> {
        self.gif_catalog(thread.account_id.clone(), None, Some(thread))
            .await
    }

    pub(crate) async fn search_gifs(
        self: &Arc<Self>,
        account: String,
        query: String,
        cursor: Option<String>,
        thread: Option<Thread>,
    ) -> Result<Value> {
        if query.trim().is_empty()
            || query.len() > 512
            || query.contains('\0')
            || cursor.as_deref().is_some_and(|value| !valid_token(value))
        {
            return Err(Failure::Invalid);
        }
        self.gif_catalog(account, Some(Search { query, cursor }), thread)
            .await
    }

    async fn gif_catalog(
        self: &Arc<Self>,
        account: String,
        search: Option<Search>,
        target: Option<Thread>,
    ) -> Result<Value> {
        if !is_valid_id(&account)
            || target
                .as_ref()
                .is_some_and(|thread| !valid_thread(thread, &account))
        {
            return Err(Failure::Invalid);
        }
        let previous = if let Some(search) = &search
            && let Some(cursor) = &search.cursor
        {
            let contexts = lock(&self.saved_gifs);
            let proof = contexts
                .entries
                .get(&account)
                .filter(|proof| {
                    proof.expires > Instant::now()
                        && proof.target.as_ref().map(|(thread, _)| thread) == target.as_ref()
                        && proof
                            .next
                            .as_ref()
                            .is_some_and(|(query, next)| query == &search.query && next == cursor)
                })
                .ok_or(Failure::Conflict)?;
            proof.original.current(self)?;
            Some(proof.clone())
        } else {
            None
        };
        let flight = match &previous {
            Some(proof) => proof.original.flight.clone(),
            None => Flight::capture(self, &account)?,
        };
        if flight.me.is_none() {
            return Err(Failure::Unavailable);
        }
        flight.require(
            if search.is_some() {
                "gifs.search"
            } else {
                "gifs.list"
            },
            &json!({"account_id":account,"limit":ROWS}),
        )?;
        let revoke = self
            .core
            .host()
            .connected_account_token(&flight.plugin, &account)
            .ok_or(Failure::Unavailable)?;
        let scope = Arc::new(Scope { revoke });
        self.admit(super::Job::SavedGifs(Box::new(Job::new(Operation::List {
            flight,
            scope,
            search,
            target,
            previous,
        }))))
        .await
    }

    pub(crate) async fn send_gif(
        self: &Arc<Self>,
        thread: Thread,
        context: String,
        id: String,
    ) -> Result<Value> {
        if !is_valid_id(&thread.account_id)
            || !valid_thread(&thread, &thread.account_id)
            || !valid_token(&context)
            || !valid_token(&id)
        {
            return Err(Failure::Invalid);
        }
        let proof = self.gif_proof(&thread.account_id, &context, &id)?;
        if proof.target.as_ref().map(|(target, _)| target) != Some(&thread) {
            return Err(Failure::Conflict);
        }
        proof.original.flight.require(
            "gifs.send",
            &json!({"account_id":thread.account_id,"chat_id":thread.chat_id,"gif_id":id}),
        )?;
        self.admit(super::Job::SavedGifs(Box::new(Job::new(Operation::Send {
            proof,
            id,
        }))))
        .await
    }

    fn gif_proof(&self, account: &str, context: &str, id: &str) -> Result<Arc<Proof>> {
        let mut contexts = lock(&self.saved_gifs);
        contexts.prune();
        let proof = contexts
            .entries
            .get(account)
            .filter(|proof| proof.context == context && proof.expires > Instant::now())
            .cloned()
            .ok_or(Failure::Conflict)?;
        if !proof.issued.contains(id) {
            return Err(Failure::Invalid);
        }
        Ok(proof)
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
        let proof = self.gif_proof(&account, &context, &id)?;
        self.admit(super::Job::SavedGifs(Box::new(Job::new(Operation::Open {
            proof,
            id,
            mode,
        }))))
        .await
    }

    pub(super) async fn original_media_call(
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
        let sent = method == "gifs.send";
        live(original, self, deadline)
            .map_err(|error| if sent { Failure::OutcomeUnknown } else { error })?;
        result.map_err(|error| {
            if sent && !super::ordinary_actions::definite(&error) {
                Failure::OutcomeUnknown
            } else {
                Failure::from(&error)
            }
        })
    }

    pub(super) async fn saved_gifs_work(
        self: &Arc<Self>,
        job: Job,
        life: Arc<Life>,
    ) -> Result<Value> {
        let _busy = job.busy;
        let deadline = job.deadline;
        match job.operation {
            Operation::List {
                flight,
                scope,
                search,
                target,
                previous,
            } => {
                self.saved_gifs_list_work(flight, scope, (search, target), previous, deadline, life)
                    .await
            }
            Operation::Send { proof, id } => self.send_gif_work(proof, id, deadline, life).await,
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
        query: (Option<Search>, Option<Thread>),
        previous: Option<Arc<Proof>>,
        deadline: Instant,
        life: Arc<Life>,
    ) -> Result<Value> {
        let (search, target) = query;
        flight.control(self)?;
        if scope.revoke.is_cancelled() {
            return Err(Failure::Conflict);
        }
        let owner = self
            .core
            .accounts()
            .storage_observation_for(&flight.account)
            .await?;
        if owner.owner().plugin_id != flight.plugin
            || previous
                .as_ref()
                .is_some_and(|prior| prior.original.owner != owner)
        {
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
        let check = original.clone();
        let service = self.clone();
        let old_target = previous.as_ref().and_then(|proof| proof.target.clone());
        let target = self
            .read("gif_list_target", life.clone(), binding, move |db| {
                live(&check, &service, deadline)?;
                let target = target
                    .map(|thread| {
                        let rows = Target::capture(
                            db.conn(),
                            &check.owner,
                            &thread.chat_id,
                            thread.topic_id.as_deref(),
                            None,
                        )
                        .map_err(|_| Failure::Conflict)?;
                        Ok::<_, Failure>((thread, rows))
                    })
                    .transpose()?;
                if old_target.is_some() && old_target != target {
                    return Err(Failure::Conflict);
                }
                Ok(target)
            })
            .await?;
        let params = if let Some(search) = &search {
            serde_json::to_value(GifsSearchParams {
                account_id: original.flight.account.clone(),
                query: search.query.clone(),
                limit: Some(ROWS),
                cursor: search.cursor.clone(),
            })
        } else {
            serde_json::to_value(GifsListParams {
                account_id: original.flight.account.clone(),
                limit: Some(ROWS),
            })
        }
        .map_err(|_| Failure::Internal)?;
        let method = if search.is_some() {
            "gifs.search"
        } else {
            "gifs.list"
        };
        let raw = self
            .original_media_call(&original, method, params, deadline)
            .await?;
        let (gifs, issued, next) = project(raw, search.is_some())?;
        let context = token().ok_or(Failure::Internal)?;
        let mut value = json!({"context":context,"gifs":gifs});
        if search.is_some() {
            value["nextCursor"] = json!(next);
        }
        let next = search.map(|search| search.query).zip(next);
        let check = original.clone();
        let service = self.clone();
        let binding = self
            .core
            .accounts()
            .storage_binding_for_observation(&original.owner)
            .await?;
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
                next,
                target,
            }),
        );
        Ok(value)
    }

    async fn send_gif_work(
        self: &Arc<Self>,
        proof: Arc<Proof>,
        id: String,
        deadline: Instant,
        life: Arc<Life>,
    ) -> Result<Value> {
        let deadline = deadline.min(proof.expires);
        let original = &proof.original;
        let _consumed = ConsumedScope(original.scope.clone());
        live(original, self, deadline)?;
        let (thread, target) = proof.target.clone().ok_or(Failure::Conflict)?;
        let binding = self
            .core
            .accounts()
            .storage_binding_for_observation(&original.owner)
            .await?;
        let service = self.clone();
        let check = original.clone();
        let rows = target.clone();
        self.read("gif_send_target", life.clone(), binding, move |db| {
            live(&check, &service, deadline)?;
            rows.check_destination(db.conn(), &check.flight.account)
                .map_err(|_| Failure::Conflict)
        })
        .await?;
        let params = serde_json::to_value(GifsSendParams {
            account_id: thread.account_id,
            chat_id: thread.chat_id.clone(),
            topic_id: thread.topic_id.clone(),
            gif_id: id,
            ..Default::default()
        })
        .map_err(|_| Failure::Internal)?;
        let raw = self
            .original_media_call(original, "gifs.send", params, deadline)
            .await?;
        if serde_json::to_vec(&raw)
            .map_err(|_| Failure::OutcomeUnknown)?
            .len()
            > 128 * 1024
        {
            return Err(Failure::OutcomeUnknown);
        }
        let result: MessageResult =
            serde_json::from_value(raw).map_err(|_| Failure::OutcomeUnknown)?;
        let item = result.message;
        if item
            .id
            .parse::<i32>()
            .ok()
            .is_none_or(|id| id <= 0 || id.to_string() != item.id)
            || item.chat_id != thread.chat_id
            || item.topic_id != thread.topic_id
            || item.direction != Direction::Out
            || item.is_scheduled == Some(true)
            || item
                .media
                .as_ref()
                .is_none_or(|media| media.kind != MediaKind::Gif)
            || item
                .reply_to
                .as_ref()
                .map(|reply| reply.message_id.as_str())
                != thread.topic_id.as_deref()
            || item.reply_to.as_ref().is_some_and(|reply| {
                reply
                    .chat_id
                    .as_ref()
                    .is_some_and(|chat| chat != &thread.chat_id)
            })
        {
            return Err(Failure::OutcomeUnknown);
        }
        let binding = self
            .core
            .accounts()
            .storage_binding_for_observation(&original.owner)
            .await
            .map_err(|_| Failure::OutcomeUnknown)?;
        let expected = original.clone();
        let service = self.clone();
        let id = item.id.clone();
        let applied = self
            .core
            .managed_proofs()
            .with_transaction(move |full| {
                let _life = life;
                live(&expected, &service, deadline)?;
                let applied = full
                    .apply_confirmed_gif(&expected.owner, &binding, &target, &item)
                    .map_err(|_| Failure::OutcomeUnknown)?;
                live(&expected, &service, deadline)?;
                Ok::<_, Failure>(applied)
            })
            .await
            .map_err(|_| Failure::OutcomeUnknown)?
            .map_err(|_| Failure::OutcomeUnknown)?;
        self.core.bus().publish_local("gif_send", applied);
        Ok(json!({"messageId": id}))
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
            .original_media_call(original, mode.method(), params, deadline)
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
