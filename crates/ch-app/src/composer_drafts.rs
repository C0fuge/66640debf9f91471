use crate::{
    App,
    bridge::validate_spans,
    replies::{OwnerContext, Selection},
    wire::{Failure, Result, Span, Thread},
};
use ch_core::runtime::AccountStorageBinding;
use ch_db::{
    rusqlite::Connection,
    types::{ConversationRow, DraftRow, MessageRow, TopicRow},
};
use ch_protocol::{
    Empty,
    common::is_valid_id,
    dto::{Draft, Entity, EntityType},
    methods::DraftsSaveParams,
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const MAX_CHARS: usize = 4096;
const MAX_ENTITIES: usize = 256;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct DraftEdit {
    text: String,
    entities: Vec<Span>,
    reply_message_id: Option<String>,
    reply_to: Option<Selection>,
}

struct Snapshot {
    chat: ConversationRow,
    topic: Option<TopicRow>,
    draft: Option<DraftRow>,
}

impl Snapshot {
    fn read(conn: &Connection, thread: &Thread, owner: &AccountStorageBinding) -> Result<Self> {
        if owner.is_revoked() {
            return Err(Failure::Conflict);
        }
        let chat = ch_db::get_conversation(conn, &thread.account_id, &thread.chat_id)?
            .filter(|chat| !chat.is_gone)
            .ok_or(Failure::Missing)?;
        let topic = thread
            .topic_id
            .as_deref()
            .map(|id| {
                ch_db::get_topic(conn, chat.id, id)?
                    .filter(|topic| !topic.is_gone)
                    .ok_or(Failure::Missing)
            })
            .transpose()?;
        let draft =
            ch_db::get_draft_snapshot(conn, chat.id, thread.topic_id.as_deref().unwrap_or(""))?;
        Ok(Self { chat, topic, draft })
    }

    fn revision(&self, thread: &Thread, owner: &AccountStorageBinding) -> Result<String> {
        let row = self.draft.as_ref();
        let bytes = serde_json::to_vec(&(
            thread,
            owner.owner().created_at,
            self.chat.id,
            self.chat.created_at,
            self.topic
                .as_ref()
                .map(|topic| (topic.id, topic.created_at)),
            row.map(|row| row.updated_at),
            row.map(DraftRow::to_dto),
        ))
        .map_err(|_| Failure::Internal)?;
        Ok(format!("{:x}", Sha256::digest(bytes)))
    }

    fn writable(&self) -> Result<()> {
        if self.chat.can_post == Some(false)
            || self.topic.as_ref().is_some_and(|topic| topic.closed)
        {
            return Err(Failure::Conflict);
        }
        Ok(())
    }

    fn reply(&self, conn: &Connection, thread: &Thread, id: &str) -> Result<Option<MessageRow>> {
        if !is_valid_id(id) || id.starts_with("local:") {
            return Ok(None);
        }
        Ok(ch_db::get_message(conn, self.chat.id, id)?.filter(|row| {
            row.topic_id == thread.topic_id
                && row.deleted_at.is_none()
                && !row.is_scheduled
                && !matches!(row.delivery.as_deref(), Some("sending" | "failed"))
        }))
    }

    fn view(
        &self,
        conn: &Connection,
        thread: &Thread,
        owner: &AccountStorageBinding,
        context: Option<OwnerContext>,
    ) -> Result<Value> {
        let revision = self.revision(thread, owner)?;
        let row = self.draft.as_ref();
        let reply_message_id = row.and_then(|row| row.reply_to.as_deref());
        let reply =
            if let (Some(id), Some(context)) = (reply_message_id, context) {
                self.reply(conn, thread, id)?.map(|reply| {
                // Draft previews are plain text and cannot conceal individual spans.
                let spoiler = reply.entities.as_ref().is_some_and(|entities| {
                    entities.iter().any(|entity| entity.kind == EntityType::Spoiler)
                });
                let preview = reply.text.as_deref().filter(|text| !spoiler && !text.is_empty())
                    .or_else(|| reply.media.as_ref().map(|media| media.kind.as_str()));
                json!({
                    "messageId": id, "rowKey":reply.id.to_string(),"ownerContext":context,
                    "preview":preview.unwrap_or("Message").chars().take(180).collect::<String>(),
                    "previewLabel":preview.is_none().then_some("Message"),
                })
            })
            } else {
                None
            };
        let text = row.map_or("", |row| row.text.as_str());
        let entities = row
            .and_then(|row| row.entities.as_ref())
            .cloned()
            .unwrap_or_default();
        validate_draft(text, &entities).map_err(|_| Failure::Unsupported)?;
        if owner.is_revoked() {
            return Err(Failure::Conflict);
        }
        Ok(json!({
            "thread":thread, "revision":revision, "text":text, "replyMessageId":reply_message_id,
            "entities":entities.into_iter().map(Span::from).collect::<Vec<_>>(), "reply":reply,
        }))
    }
}

fn validate_scope(thread: &Thread) -> Result<()> {
    if !is_valid_id(&thread.account_id)
        || !is_valid_id(&thread.chat_id)
        || thread
            .topic_id
            .as_deref()
            .is_some_and(|id| !is_valid_id(id))
    {
        return Err(Failure::Invalid);
    }
    Ok(())
}

fn validate_revision(revision: &str) -> Result<()> {
    if revision.len() != 64
        || !revision
            .bytes()
            .all(|ch| ch.is_ascii_digit() || (b'a'..=b'f').contains(&ch))
    {
        return Err(Failure::Invalid);
    }
    Ok(())
}

fn validate_draft(text: &str, entities: &[Entity]) -> Result<()> {
    if text.len() > MAX_CHARS * 4
        || text.chars().count() > MAX_CHARS
        || entities.len() > MAX_ENTITIES
        || entities.iter().any(|e| {
            e.url.as_ref().is_some_and(|url| url.len() > 2048)
                || e.language
                    .as_ref()
                    .is_some_and(|language| language.len() > 256)
                || e.user_id.as_deref().is_some_and(|id| !is_valid_id(id))
                || e.custom_emoji_id
                    .as_deref()
                    .is_some_and(|id| !is_valid_id(id))
        })
    {
        return Err(Failure::Invalid);
    }
    validate_spans(text, entities)
}

impl App {
    pub(crate) async fn composer_draft(&self, thread: Thread) -> Result<Value> {
        validate_scope(&thread)?;
        let owner = self
            .core
            .accounts()
            .storage_binding_for(&thread.account_id)
            .await?;
        let context = self.text_admissions.replies.register(owner.observation());
        self.read(move |db| {
            Snapshot::read(db.conn(), &thread, &owner)?.view(db.conn(), &thread, &owner, context)
        })
        .await
    }

    pub(crate) async fn save_composer_draft(
        &self,
        thread: Thread,
        expected_revision: String,
        edit: DraftEdit,
    ) -> Result<Value> {
        validate_scope(&thread)?;
        validate_revision(&expected_revision)?;
        let entities = edit
            .entities
            .into_iter()
            .map(Entity::from)
            .collect::<Vec<_>>();
        validate_draft(&edit.text, &entities)?;
        let accounts = self.core.accounts();
        let owner = if let Some(reply) = edit.reply_to.as_ref() {
            let observation = self
                .text_admissions
                .replies
                .resolve(&thread.account_id, reply)?;
            accounts
                .storage_binding_for_observation(&observation)
                .await?
        } else {
            accounts.storage_binding_for(&thread.account_id).await?
        };
        let context = self.text_admissions.replies.register(owner.observation());
        let (view, applied) = self
            .core
            .ingest()
            .with_ingest(move |ingest| -> Result<_> {
                let conn = ingest.db().conn();
                let snapshot = Snapshot::read(conn, &thread, &owner)?;
                if snapshot.revision(&thread, &owner)? != expected_revision {
                    return Err(Failure::Conflict);
                }
                if let Some(id) = edit.reply_message_id.as_deref() {
                    if !is_valid_id(id) || id.starts_with("local:") {
                        return Err(Failure::Invalid);
                    }
                    if let Some(selection) = edit.reply_to.as_ref() {
                        if selection.message_id != id
                            || snapshot
                                .reply(conn, &thread, id)?
                                .is_none_or(|row| row.id.to_string() != selection.row_key)
                        {
                            return Err(Failure::Conflict);
                        }
                    } else if snapshot
                        .draft
                        .as_ref()
                        .and_then(|row| row.reply_to.as_deref())
                        != Some(id)
                    {
                        return Err(Failure::Conflict);
                    }
                } else if edit.reply_to.is_some() {
                    return Err(Failure::Invalid);
                }
                let body = Draft {
                    text: edit.text,
                    entities: (!entities.is_empty()).then_some(entities),
                    reply_to: edit.reply_message_id,
                    ..Draft::default()
                };
                let applied = ingest
                    .apply_draft(
                        &thread.account_id,
                        &thread.chat_id,
                        thread.topic_id.as_deref(),
                        &body,
                    )
                    .map_err(|_| Failure::Internal)?;
                let view =
                    Snapshot::read(conn, &thread, &owner)?.view(conn, &thread, &owner, context)?;
                Ok((view, applied))
            })
            .await??;
        if !applied.changes.is_empty() {
            self.core.bus().publish_local("composer", applied);
        }
        Ok(view)
    }

    pub(crate) async fn sync_composer_draft(
        &self,
        thread: Thread,
        expected_revision: String,
    ) -> Result<Value> {
        validate_scope(&thread)?;
        validate_revision(&expected_revision)?;
        // A dropped renderer waiter does not release the active native write.
        let slot = self
            .draft_sync
            .clone()
            .try_lock_owned()
            .map_err(|_| Failure::Conflict)?;
        let owner = self
            .core
            .accounts()
            .storage_binding_for(&thread.account_id)
            .await?;
        let host = self.core.host().clone();
        let plugin = owner.owner().plugin_id.clone();
        if plugin != "telegram"
            || !host
                .plugin_state(&plugin)
                .and_then(|state| state.capabilities().cloned())
                .is_some_and(|caps| caps.has("drafts.sync"))
        {
            return Err(Failure::Unsupported);
        }
        let run = host
            .running_account_token(&plugin, &thread.account_id)
            .ok_or(Failure::Unavailable)?;
        let owner = std::sync::Arc::new(owner);
        let held = owner.clone();
        let target = thread.clone();
        let draft = self
            .read(move |db| {
                let snapshot = Snapshot::read(db.conn(), &target, &held)?;
                snapshot.writable()?;
                if snapshot.revision(&target, &held)? != expected_revision {
                    return Err(Failure::Conflict);
                }
                let mut draft = snapshot
                    .draft
                    .as_ref()
                    .map(DraftRow::to_dto)
                    .unwrap_or_default();
                validate_draft(&draft.text, draft.entities.as_deref().unwrap_or_default())?;
                if let Some(id) = draft.reply_to.as_deref()
                    && snapshot.reply(db.conn(), &target, id)?.is_none()
                {
                    return Err(Failure::Conflict);
                }
                draft.ext = None;
                Ok(draft)
            })
            .await?;
        let stop = self.stop.clone();
        let directory = (self._lock.clone(), self._demo.clone());
        tokio::spawn(async move {
            let _retained = (slot, directory);
            if owner.is_revoked() || run.is_cancelled() || stop.is_cancelled() {
                return Err(Failure::Unavailable);
            }
            let params = DraftsSaveParams {
                account_id: thread.account_id,
                chat_id: thread.chat_id,
                topic_id: thread.topic_id,
                draft,
            };
            let cancel = run.child_token();
            let request = host.call_raw(
                &plugin,
                "drafts.save",
                serde_json::to_value(params).map_err(|_| Failure::Internal)?,
                Some(cancel.clone()),
            );
            tokio::pin!(request);
            let raw = tokio::select! {
                biased;
                _ = stop.cancelled() => {cancel.cancel(); request.await},
                result = &mut request => result,
            }
            .map_err(|error| Failure::from(&error))?;
            let _: Empty = serde_json::from_value(raw).map_err(|_| Failure::Internal)?;
            Ok(Value::Null)
        })
        .await
        .map_err(|_| Failure::Unavailable)?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ch_core::{
        host::MemorySecretStore,
        runtime::{CoreConfig, NewAccount},
    };
    use std::{path::Path, sync::Arc};

    async fn open(root: &Path) -> App {
        let mut config = CoreConfig::new(root, Arc::new(MemorySecretStore::new()));
        config.autostart = false;
        App::open(config, None).await.unwrap()
    }

    fn draft_request(thread: &Value, before: &Value, text: &str, entities: Value) -> Value {
        json!({"method":"saveComposerDraft","params":{"thread":thread,"expectedRevision":before["revision"],
            "edit":{"text":text,"entities":entities,"replyMessageId":null,"replyTo":null}}})
    }

    async fn read(app: &App, thread: &Value) -> Value {
        let reply = app
            .request(json!({"method":"getComposerDraft","params":{"thread":thread}}))
            .await;
        assert_eq!(reply["ok"], true);
        reply["value"].clone()
    }

    async fn chat_row(app: &App, archived: bool) -> Value {
        let reply = app
            .request(json!({
                "method": "listChats", "params": {"accountId": "owner", "archived": archived},
            }))
            .await;
        assert_eq!(reply["ok"], true, "{reply}");
        reply["value"][0].clone()
    }

    async fn expect_root_draft_change(
        changes: &mut tokio::sync::broadcast::Receiver<crate::Invalidation>,
    ) {
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                if matches!(changes.recv().await.unwrap(), crate::Invalidation::ComposerDraft {
                    account_id, chat_id, topic_id: None
                } if account_id == "owner" && chat_id == "chat")
                {
                    break;
                }
            }
        })
        .await
        .expect("committed root draft change");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn draft_roundtrip_restores_per_topic_and_never_adopts_another_revision() {
        let dir = tempfile::tempdir().unwrap();
        let plugin = dir.path().join("plugins/test_drafts");
        std::fs::create_dir_all(&plugin).unwrap();
        std::fs::write(plugin.join("plugin.json"), json!({"id":"test_drafts","name":"Draft fixture",
            "version":"0.0.1","api_version":"1.0.0","entry":["unused-fixture"],"brand_color":"#123456",
            "multi_account":true,"auth_methods":["none"]}).to_string()).unwrap();
        let app = open(dir.path()).await;
        app.core
            .accounts()
            .add(NewAccount::new("test_drafts").id("owner").no_start())
            .await
            .unwrap();
        app.core
            .ingest()
            .with_ingest(|ingest| {
                let db = ingest.db().conn();
                let chat = ch_db::insert_conversation(
                    db,
                    &ConversationRow {
                        account_id: "owner".into(),
                        chat_id: "chat".into(),
                        kind: "group".into(),
                        ..Default::default()
                    },
                )
                .unwrap();
                ch_db::insert_topic(
                    db,
                    &TopicRow {
                        conversation_id: chat,
                        topic_id: "topic".into(),
                        title: "Draft topic".into(),
                        ..Default::default()
                    },
                )
                .unwrap();
            })
            .await
            .unwrap();
        let chat = json!({"accountId":"owner","chatId":"chat","topicId":null});
        let topic = json!({"accountId":"owner","chatId":"chat","topicId":"topic"});
        let old_chat = read(&app, &chat).await;
        let old_topic = read(&app, &topic).await;
        let spans = json!([{"type":"italic","offset":2,"length":4}]);
        let saved = app
            .request(draft_request(&topic, &old_topic, "😀note", spans.clone()))
            .await;
        assert_eq!(saved["ok"], true);
        assert_eq!(saved["value"]["entities"], spans);
        let invalid = app
            .request(draft_request(
                &topic,
                &saved["value"],
                "😀note",
                json!([{"type":"bold","offset":1,"length":1}]),
            ))
            .await;
        assert_eq!(invalid["error"]["code"], "invalid_request");
        assert_eq!(
            app.request(draft_request(&topic, &old_chat, "overlap", json!([])))
                .await["error"]["code"],
            "conflict"
        );
        assert_eq!(
            app.request(draft_request(&topic, &old_topic, "old write", json!([])))
                .await["error"]["code"],
            "conflict"
        );
        assert_eq!(read(&app, &chat).await["text"], "");
        assert!(chat_row(&app, false).await.get("draftPreview").is_none());
        app.shutdown().await;
        drop(app);
        let reopened = open(dir.path()).await;
        let current = read(&reopened, &topic).await;
        assert_eq!(current["text"], "😀note");
        assert_eq!(current["entities"], spans);
        assert_eq!(current["revision"], saved["value"]["revision"]);
        let cleared = reopened
            .request(draft_request(&topic, &current, "", json!([])))
            .await;
        assert_eq!(cleared["value"]["text"], "");
        assert_ne!(cleared["value"]["revision"], old_topic["revision"]);
        let root = read(&reopened, &chat).await;
        assert_eq!(root["text"], "");
        let mut changes = reopened.subscribe();
        let saved = reopened
            .request(draft_request(&chat, &root, " \n  Root\t draft ", json!([])))
            .await;
        assert_eq!(saved["ok"], true, "{saved}");
        expect_root_draft_change(&mut changes).await;
        assert_eq!(
            chat_row(&reopened, false).await["draftPreview"],
            "Root draft"
        );

        reopened
            .read(|db| {
                let mut row = ch_db::get_conversation(db.conn(), "owner", "chat")?.unwrap();
                row.archived = true;
                ch_db::update_conversation(db.conn(), &row)?;
                Ok(())
            })
            .await
            .unwrap();
        assert_eq!(
            chat_row(&reopened, true).await["draftPreview"],
            "Root draft"
        );
        let cleared = reopened
            .request(draft_request(&chat, &saved["value"], "", json!([])))
            .await;
        assert_eq!(cleared["ok"], true, "{cleared}");
        expect_root_draft_change(&mut changes).await;
        assert!(
            chat_row(&reopened, true)
                .await
                .get("draftPreview")
                .is_none()
        );
        reopened.shutdown().await;
    }
}
