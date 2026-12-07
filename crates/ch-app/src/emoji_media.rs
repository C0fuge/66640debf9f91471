//! Original-run custom emoji pack / message selections and explicit playable media.
use super::{
    Life, Service,
    saved_gifs::live,
    sticker_favorites::{Flight, Original, Scope, token},
};
use crate::{
    cached_media::{EmojiTarget, ProfilePhotoDbCheck, valid_token},
    replies::Selection,
    wire::{Failure, Result, Thread},
};
use ch_core::runtime::AccountStorageObservation;
use ch_protocol::{
    common::is_valid_id,
    dto::{EntityType, StickerFormat, StickerPack, StickerPackKind},
    methods::{EmojiCustomFilesResult, PackResult, PacksResult, PathResult},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};
use tokio::time::Instant;

const MAX_PACKS: usize = 256;
const MAX_DOCUMENTS: usize = 512;
const MAX_CONTEXTS: usize = 128;
const TTL: Duration = Duration::from_secs(300);
const DEADLINE: Duration = Duration::from_secs(60);

#[derive(Clone, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum Source {
    Pack {
        context: String,
        emoji_id: String,
    },
    Message {
        thread: Thread,
        selection: Selection,
        emoji_id: String,
    },
    Animated {
        emoji: String,
    },
}

fn emoji_id(id: &str) -> bool {
    id.parse::<i64>()
        .ok()
        .is_some_and(|number| number > 0 && number.to_string() == id)
}

fn symbol(text: &str) -> bool {
    !text.trim().is_empty() && text.len() <= 128 && !text.contains('\0')
}

struct Proof {
    original: Original,
    token: String,
    ids: BTreeSet<String>,
    expires: Instant,
}

impl Proof {
    fn current(&self, service: &Service) -> Result<()> {
        if self.expires <= Instant::now() {
            return Err(Failure::Conflict);
        }
        self.original.current(service)
    }
}

#[derive(Default)]
pub(super) struct Contexts {
    catalogs: BTreeMap<String, Arc<Proof>>,
    packs: BTreeMap<String, Arc<Proof>>,
}
impl Contexts {
    pub(super) fn close(&mut self) {
        for proof in self.catalogs.values() {
            proof.original.scope.revoke.cancel();
        }
        self.catalogs.clear();
        self.packs.clear();
    }

    fn prune(&mut self, service: &Service) {
        self.catalogs
            .retain(|_, proof| proof.current(service).is_ok());
        self.packs.retain(|_, proof| proof.current(service).is_ok());
    }
}

enum Operation {
    List(Flight),
    Pack(Arc<Proof>, String),
    Custom(Arc<Proof>, String),
    Animated(Flight, String),
    Message(Flight, Box<AccountStorageObservation>, Thread, Selection, String),
}

pub(super) struct Job {
    operation: Operation,
    deadline: Instant,
}
impl Job {
    fn new(operation: Operation) -> Self {
        Self {
            operation,
            deadline: Instant::now() + DEADLINE,
        }
    }
    pub(super) fn opens_media(&self) -> bool {
        matches!(
            self.operation,
            Operation::Custom(..) | Operation::Animated(..) | Operation::Message(..)
        )
    }
}

fn bounded(raw: &Value, bytes: usize) -> Result<()> {
    if serde_json::to_vec(raw)
        .map_err(|_| Failure::Internal)?
        .len()
        > bytes
    {
        return Err(Failure::Unsupported);
    }
    Ok(())
}

fn pack_row(pack: &StickerPack) -> Result<Value> {
    if pack.kind != StickerPackKind::Emoji
        || pack.installed != Some(true)
        || !valid_token(&pack.id)
        || pack.title.trim().is_empty()
        || pack.title.len() > 512
        || pack.count > MAX_DOCUMENTS as u64
    {
        return Err(Failure::Unsupported);
    }
    Ok(json!({"id":pack.id,"title":pack.title,"count":pack.count}))
}

impl Service {
    fn emoji_flight(&self, account: &str, method: &str) -> Result<Flight> {
        if !is_valid_id(account) {
            return Err(Failure::Invalid);
        }
        let flight = Flight::capture(self, account)?;
        if flight.me.is_none() {
            return Err(Failure::Unavailable);
        }
        flight.require(method, &json!({"account_id":account}))?;
        Ok(flight)
    }

    async fn emoji_original(&self, flight: Flight) -> Result<Original> {
        flight.control(self)?;
        let revoke = self
            .core
            .host()
            .connected_account_token(&flight.plugin, &flight.account)
            .ok_or(Failure::Unavailable)?;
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
            scope: Arc::new(Scope { revoke }),
        };
        original.current(self)?;
        Ok(original)
    }

    pub(crate) async fn list_emoji_packs(self: &Arc<Self>, account: String) -> Result<Value> {
        let flight = self.emoji_flight(&account, "emoji.packs")?;
        self.admit(super::Job::EmojiMedia(Box::new(Job::new(Operation::List(
            flight,
        )))))
        .await
    }

    pub(crate) async fn open_emoji_pack(
        self: &Arc<Self>,
        account: String,
        context: String,
        pack_id: String,
    ) -> Result<Value> {
        if !is_valid_id(&account) || !valid_token(&context) || !valid_token(&pack_id) {
            return Err(Failure::Invalid);
        }
        let proof = self.emoji_proof(&account, &context, &pack_id, true)?;
        self.admit(super::Job::EmojiMedia(Box::new(Job::new(Operation::Pack(
            proof, pack_id,
        )))))
        .await
    }

    fn emoji_proof(
        &self,
        account: &str,
        context: &str,
        id: &str,
        catalog: bool,
    ) -> Result<Arc<Proof>> {
        let mut contexts = self
            .emoji_media
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        contexts.prune(self);
        let entries = if catalog {
            &contexts.catalogs
        } else {
            &contexts.packs
        };
        let proof = entries
            .get(account)
            .filter(|proof| proof.token == context)
            .ok_or(Failure::Conflict)?;
        if !proof.ids.contains(id) {
            return Err(Failure::Invalid);
        }
        Ok(proof.clone())
    }

    pub(crate) async fn open_emoji_media(
        self: &Arc<Self>,
        account: String,
        source: Source,
    ) -> Result<Value> {
        if !is_valid_id(&account) {
            return Err(Failure::Invalid);
        }
        let operation = match source {
            Source::Pack {
                context,
                emoji_id: id,
            } if valid_token(&context) && emoji_id(&id) => {
                Operation::Custom(self.emoji_proof(&account, &context, &id, false)?, id)
            }
            Source::Animated { emoji } if symbol(&emoji) => {
                Operation::Animated(self.emoji_flight(&account, "emoji.animated")?, emoji)
            }
            Source::Message {
                thread,
                selection,
                emoji_id: id,
            } if thread.account_id == account
                && is_valid_id(&thread.chat_id)
                && thread.topic_id.as_deref().is_none_or(is_valid_id)
                && selection.bounded()
                && emoji_id(&id) =>
            {
                let flight = self.emoji_flight(&account, "emoji.custom_files")?;
                let owner = self.replies.replies.resolve(&account, &selection)?;
                Operation::Message(flight, Box::new(owner), thread, selection, id)
            }
            _ => return Err(Failure::Invalid),
        };
        self.admit(super::Job::EmojiMedia(Box::new(Job::new(operation))))
            .await
    }

    pub(super) async fn emoji_media_work(
        self: &Arc<Self>,
        job: Job,
        life: Arc<Life>,
    ) -> Result<Value> {
        let deadline = job.deadline;
        match job.operation {
            Operation::List(flight) => {
                let original = self.emoji_original(flight).await?;
                let response = self
                    .original_media_call(
                        &original,
                        "emoji.packs",
                        json!({"account_id":original.flight.account}),
                        deadline,
                    )
                    .await?;
                bounded(&response, 192 * 1024)?;
                let response: PacksResult =
                    serde_json::from_value(response).map_err(|_| Failure::Unsupported)?;
                if response.packs.len() > MAX_PACKS {
                    return Err(Failure::Unsupported);
                }
                let mut ids = BTreeSet::new();
                let mut packs = Vec::new();
                for pack in response.packs {
                    if !ids.insert(pack.id.clone()) {
                        return Err(Failure::Unsupported);
                    }
                    packs.push(pack_row(&pack)?);
                }
                let context = self
                    .publish_emoji_proof(original, ids, None, deadline, life)
                    .await?;
                Ok(json!({"context":context,"packs":packs}))
            }
            Operation::Pack(proof, pack_id) => {
                proof.current(self)?;
                let deadline = deadline.min(proof.expires);
                let original = &proof.original;
                let response = self
                    .original_media_call(
                        original,
                        "emoji.pack",
                        json!({"account_id":original.flight.account,"pack_id":pack_id}),
                        deadline,
                    )
                    .await?;
                bounded(&response, 256 * 1024)?;
                let response: PackResult =
                    serde_json::from_value(response).map_err(|_| Failure::Unsupported)?;
                if response.pack.id != pack_id || response.stickers.len() > MAX_DOCUMENTS {
                    return Err(Failure::Unsupported);
                }
                let pack = pack_row(&response.pack)?;
                let mut ids = BTreeSet::new();
                let mut items = Vec::new();
                for item in response.stickers {
                    let emoji = item
                        .emoji
                        .filter(|emoji| symbol(emoji))
                        .ok_or(Failure::Unsupported)?;
                    if item.pack_id.as_deref() != Some(&pack_id)
                        || !emoji_id(&item.id)
                        || !ids.insert(item.id.clone())
                        || !matches!(
                            item.format,
                            StickerFormat::Static | StickerFormat::Animated | StickerFormat::Video
                        )
                    {
                        return Err(Failure::Unsupported);
                    }
                    items.push(json!({"id":item.id,"emoji":emoji,"format":item.format,"premium":item.premium}));
                }
                let context = self
                    .publish_emoji_proof(original.clone(), ids, Some(proof), deadline, life)
                    .await?;
                Ok(json!({"context":context,"pack":pack,"items":items}))
            }
            Operation::Custom(proof, id) => {
                proof.current(self)?;
                self.emoji_file(
                    proof.original.clone(),
                    Some(id),
                    None,
                    None,
                    deadline.min(proof.expires),
                    life,
                )
                .await
            }
            Operation::Animated(flight, emoji) => {
                let original = self.emoji_original(flight).await?;
                self.emoji_file(original, None, Some(emoji), None, deadline, life)
                    .await
            }
            Operation::Message(flight, owner, thread, selection, id) => {
                let original = self.emoji_original(flight).await?;
                if original.owner != *owner {
                    return Err(Failure::Conflict);
                }
                let binding = self
                    .core
                    .accounts()
                    .storage_binding_for_observation(&owner)
                    .await?;
                let id = Arc::new(id);
                let checked = id.clone();
                let check: Arc<ProfilePhotoDbCheck> = self
                    .read("emoji_message", life.clone(), binding, move |db| {
                        let conn = db.conn();
                        let chat =
                            ch_db::get_conversation(conn, &thread.account_id, &thread.chat_id)?
                                .filter(|chat| !chat.is_gone)
                                .ok_or(Failure::Missing)?;
                        let generation = ch_db::history_generation(conn, chat.id)?;
                        let row = ch_db::get_message(conn, chat.id, &selection.message_id)?
                            .ok_or(Failure::Missing)?;
                        let row_key = selection
                            .row_key
                            .parse::<i64>()
                            .map_err(|_| Failure::Invalid)?;
                        let keep = row.entities.clone();
                        let guard: Arc<ProfilePhotoDbCheck> = Arc::new(move |db| {
                            if ch_db::history_generation(db.conn(), chat.id)? != generation {
                                return Err(Failure::Conflict);
                            }
                            let item =
                                ch_db::get_message(db.conn(), chat.id, &selection.message_id)?
                                    .ok_or(Failure::Missing)?;
                            if item.id != row_key
                                || item.created_at != row.created_at
                                || item.is_deleted()
                                || item.is_scheduled
                                || thread
                                    .topic_id
                                    .as_ref()
                                    .is_some_and(|topic| Some(topic) != item.topic_id.as_ref())
                                || item.entities != keep
                                || item.entities.as_ref().is_none_or(|entities| {
                                    !entities.iter().any(|entity| {
                                        entity.kind == EntityType::CustomEmoji
                                            && entity.custom_emoji_id.as_ref() == Some(&*checked)
                                            && !entities.iter().any(|spoiler| {
                                                spoiler.kind == EntityType::Spoiler
                                                    && entity.offset
                                                        < spoiler
                                                            .offset
                                                            .saturating_add(spoiler.length)
                                                    && spoiler.offset
                                                        < entity
                                                            .offset
                                                            .saturating_add(entity.length)
                                            })
                                    })
                                })
                            {
                                return Err(Failure::Conflict);
                            }
                            Ok(())
                        });
                        guard(db)?;
                        Ok(guard)
                    })
                    .await?;
                self.emoji_file(
                    original,
                    Some((*id).clone()),
                    None,
                    Some(check),
                    deadline,
                    life,
                )
                .await
            }
        }
    }

    async fn publish_emoji_proof(
        self: &Arc<Self>,
        original: Original,
        ids: BTreeSet<String>,
        base: Option<Arc<Proof>>,
        deadline: Instant,
        life: Arc<Life>,
    ) -> Result<String> {
        let binding = self
            .core
            .accounts()
            .storage_binding_for_observation(&original.owner)
            .await?;
        let expected = original.clone();
        let service = self.clone();
        self.read("emoji_catalog", life, binding, move |_| {
            live(&expected, &service, deadline)
        })
        .await?;
        let mut contexts = self
            .emoji_media
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        contexts.prune(self);
        live(&original, self, deadline)?;
        let account = original.flight.account.clone();
        let token = token().ok_or(Failure::Internal)?;
        let expires = base
            .as_ref()
            .map_or_else(|| Instant::now() + TTL, |proof| proof.expires);
        if let Some(base) = base {
            if contexts
                .catalogs
                .get(&account)
                .is_none_or(|current| !Arc::ptr_eq(&base, current))
            {
                return Err(Failure::Conflict);
            }
            let scope = Arc::new(Scope {
                revoke: original.scope.revoke.child_token(),
            });
            let original = Original { scope, ..original };
            if let Some(old) = contexts.packs.insert(
                account,
                Arc::new(Proof {
                    original,
                    token: token.clone(),
                    ids,
                    expires,
                }),
            ) {
                old.original.scope.revoke.cancel();
            }
        } else {
            if contexts.catalogs.len() >= MAX_CONTEXTS && !contexts.catalogs.contains_key(&account)
            {
                return Err(Failure::Conflict);
            }
            contexts.packs.remove(&account);
            if let Some(old) = contexts.catalogs.insert(
                account,
                Arc::new(Proof {
                    original,
                    token: token.clone(),
                    ids,
                    expires,
                }),
            ) {
                old.original.scope.revoke.cancel();
            }
        }
        Ok(token)
    }

    async fn emoji_file(
        self: &Arc<Self>,
        original: Original,
        id: Option<String>,
        emoji: Option<String>,
        db_check: Option<Arc<ProfilePhotoDbCheck>>,
        deadline: Instant,
        life: Arc<Life>,
    ) -> Result<Value> {
        let account = &original.flight.account;
        let (method, params) = match &id {
            Some(id) => (
                "emoji.custom_files",
                json!({"account_id":account,"ids":[id]}),
            ),
            None => (
                "emoji.animated",
                json!({"account_id":account,"emoji":emoji}),
            ),
        };
        let raw = self
            .original_media_call(&original, method, params, deadline)
            .await?;
        bounded(&raw, 16 * 1024)?;
        let standard = id.is_none();
        let path = if let Some(id) = id {
            let mut response: EmojiCustomFilesResult =
                serde_json::from_value(raw).map_err(|_| Failure::Unsupported)?;
            let path = response.files.remove(&id);
            if !response.files.is_empty() {
                return Err(Failure::Unsupported);
            }
            path
        } else {
            let response: PathResult =
                serde_json::from_value(raw).map_err(|_| Failure::Unsupported)?;
            response.path
        }
        .ok_or(Failure::Missing)?;
        if path.is_empty() || path.len() > 8192 {
            return Err(Failure::Unsupported);
        }
        let service = Arc::downgrade(self);
        let current = original.clone();
        let target = EmojiTarget {
            owner: original.owner.clone(),
            run: original.flight.run.clone(),
            scope: original.scope.revoke.clone(),
            animated_only: standard,
            db_check,
            check: Arc::new(move || {
                let service = service.upgrade().ok_or(Failure::Unavailable)?;
                current.current(&service)
            }),
            admission: Arc::new(move || {
                if Instant::now() < deadline {
                    Ok(())
                } else {
                    Err(Failure::Conflict)
                }
            }),
        };
        let descriptor = self
            .viewer
            .open_emoji_media(target, PathBuf::from(path), life)
            .await?;
        if let Err(error) = live(&original, self, deadline) {
            if let Some(id) = descriptor["sessionId"].as_str() {
                let _ = self.viewer.close_session(id);
            }
            return Err(error);
        }
        Ok(descriptor)
    }
}
