//! Contact Hub folders and their cached, cross-account memberships.
use crate::{
    App,
    events::Invalidation,
    projection,
    wire::{Failure, Result, Thread},
};
use ch_db::{
    FolderRow,
    rusqlite::{Connection, params},
};
use ch_protocol::common::is_valid_id;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

const DEFINITIONS_EPOCH: &str = "app.local_folders.definitions.v1";
const MEMBERSHIP_EPOCH: &str = "app.local_folders.membership.v1";
const MAX_FOLDERS: usize = 256;
const PAGE: usize = 100;
const PAGE_BYTES: usize = 1024 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Edit {
    #[serde(deserialize_with = "Option::deserialize")]
    id: Option<String>,
    title: String,
}

fn valid_id(id: &str) -> bool {
    is_valid_id(id) && !id.chars().any(char::is_control)
}

fn valid_thread(thread: &Thread) -> bool {
    valid_id(&thread.account_id) && valid_id(&thread.chat_id) && thread.topic_id.is_none()
}

fn valid_text(value: &str, max: usize) -> bool {
    value.chars().take(max + 1).count() <= max && !value.chars().any(char::is_control)
}

fn valid_revision(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn revision(value: &Value) -> String {
    format!("{:x}", Sha256::digest(value.to_string()))
}

fn new_id() -> Result<String> {
    let mut random = [0; 16];
    getrandom::fill(&mut random).map_err(|_| Failure::Internal)?;
    Ok(format!("{:032x}", u128::from_be_bytes(random)))
}

fn changed_epoch(conn: &Connection, key: &str) -> Result<()> {
    Ok(ch_db::set_setting(conn, key, &new_id()?)?)
}

struct Definitions {
    rows: Vec<FolderRow>,
    revision: String,
}

impl Definitions {
    fn read(conn: &Connection) -> Result<Self> {
        let count: i64 = conn
            .query_row(
                "SELECT count(*) FROM folder WHERE account_id=''",
                [],
                |row| row.get(0),
            )
            .map_err(ch_db::Error::from)?;
        if count > MAX_FOLDERS as i64 {
            return Err(Failure::Unsupported);
        }
        let rows = ch_db::list_folders(conn, "")?;
        let epoch: Option<String> = ch_db::get_setting(conn, DEFINITIONS_EPOCH)?;
        let scope = rows
            .iter()
            .map(|row| {
                json!([
                    row.id,
                    row.folder_id,
                    row.title,
                    row.position,
                    row.updated_at,
                ])
            })
            .collect::<Vec<_>>();
        let revision = revision(&json!([DEFINITIONS_EPOCH, epoch, scope]));
        Ok(Self { rows, revision })
    }

    fn view(&self) -> Value {
        let folders: Vec<_> = self
            .rows
            .iter()
            .map(|row| json!({"id":row.folder_id,"title":row.title}))
            .collect();
        json!({"revision":self.revision,"folders":folders})
    }

    fn has(&self, id: &str) -> bool {
        self.rows.iter().any(|row| row.folder_id == id)
    }
}

fn save_definitions(conn: &Connection, expected: &str, edits: Vec<Edit>) -> Result<(Value, bool)> {
    let before = Definitions::read(conn)?;
    if before.revision != expected {
        return Err(Failure::Conflict);
    }
    let old: BTreeMap<_, _> = before
        .rows
        .iter()
        .map(|row| (row.folder_id.as_str(), row))
        .collect();
    let mut kept = BTreeSet::new();
    for edit in &edits {
        if let Some(id) = &edit.id {
            if !kept.insert(id.as_str()) || !old.contains_key(id.as_str()) {
                return Err(Failure::Invalid);
            }
        }
    }
    let reordered = edits
        .iter()
        .map(|edit| edit.id.as_deref())
        .ne(before.rows.iter().map(|row| Some(row.folder_id.as_str())));
    let renamed = edits.iter().any(|edit| {
        edit.id
            .as_deref()
            .and_then(|id| old.get(id))
            .is_some_and(|row| edit.title != row.title)
    });
    if !reordered && !renamed {
        return Ok((before.view(), false));
    }
    let now = ch_db::now_millis();
    for (position, edit) in edits.iter().enumerate() {
        let (mut row, existing) = if let Some(id) = edit.id.as_deref() {
            ((*old[id]).clone(), true)
        } else {
            let folder_id = new_id()?;
            if before.has(&folder_id) || ch_db::get_folder(conn, "", &folder_id)?.is_some() {
                return Err(Failure::Conflict);
            }
            (
                FolderRow {
                    folder_id,
                    ..Default::default()
                },
                false,
            )
        };
        let position = if reordered {
            Some(position as i64)
        } else {
            row.position
        };
        if !existing || row.title != edit.title || row.position != position {
            row.title.clone_from(&edit.title);
            row.position = position;
            row.updated_at = now.max(row.updated_at.saturating_add(1));
            ch_db::upsert_folder(conn, &row)?;
        }
    }
    for id in old.keys().filter(|id| !kept.contains(**id)) {
        ch_db::delete_folder(conn, "", id)?;
    }
    changed_epoch(conn, DEFINITIONS_EPOCH)?;
    Ok((Definitions::read(conn)?.view(), true))
}

fn membership(
    conn: &Connection,
    thread: &Thread,
    definitions: &Definitions,
) -> Result<(String, Vec<String>)> {
    let account = ch_db::get_account(conn, &thread.account_id)?.ok_or(Failure::Missing)?;
    let chat = ch_db::get_conversation(conn, &thread.account_id, &thread.chat_id)?
        .filter(|chat| !chat.is_gone)
        .ok_or(Failure::Missing)?;
    let incarnation = ch_db::history_generation(conn, chat.id)?.incarnation;
    let mut query = conn
        .prepare_cached(
            "SELECT f.folder_id FROM folder_chat fc
         JOIN folder f ON f.account_id='' AND f.folder_id=fc.folder_id
         WHERE fc.folder_account_id='' AND fc.source='local' AND fc.account_id=?1 AND fc.chat_id=?2
         ORDER BY f.position, f.id",
        )
        .map_err(ch_db::Error::from)?;
    let folders = query
        .query_map([&thread.account_id, &thread.chat_id], |row| row.get(0))
        .map_err(ch_db::Error::from)?
        .collect::<ch_db::rusqlite::Result<Vec<String>>>()
        .map_err(ch_db::Error::from)?;
    let epoch: Option<String> = ch_db::get_setting(conn, MEMBERSHIP_EPOCH)?;
    let revision = revision(&json!([
        MEMBERSHIP_EPOCH,
        epoch,
        definitions.revision,
        thread,
        account.plugin_id,
        account.created_at,
        chat.id,
        chat.created_at,
        incarnation,
        folders,
    ]));
    Ok((revision, folders))
}

fn membership_view(thread: &Thread, current: (String, Vec<String>)) -> Value {
    json!({"thread":thread,"revision":current.0,"folderIds":current.1})
}

struct Cursor {
    scope: String,
    pinned: i64,
    at: Option<i64>,
    id: i64,
}

impl Cursor {
    fn parse(value: &str) -> Result<Self> {
        let mut parts = value.split(':');
        let scope = parts
            .next()
            .filter(|scope| valid_revision(scope))
            .ok_or(Failure::Invalid)?;
        let pinned = match parts.next() {
            Some("0") => 0,
            Some("1") => 1,
            _ => return Err(Failure::Invalid),
        };
        let at = match parts.next() {
            Some("none") => None,
            Some(value) => Some(parse_int(value)?),
            None => return Err(Failure::Invalid),
        };
        let id = parse_int(parts.next().ok_or(Failure::Invalid)?)?;
        if id <= 0 || parts.next().is_some() {
            return Err(Failure::Invalid);
        }
        Ok(Self {
            scope: scope.into(),
            pinned,
            at,
            id,
        })
    }

    fn render(&self) -> String {
        let at = self.at.map_or_else(|| "none".into(), |at| at.to_string());
        format!("{}:{}:{at}:{}", self.scope, self.pinned, self.id)
    }
}

fn parse_int(value: &str) -> Result<i64> {
    let number: i64 = value.parse().map_err(|_| Failure::Invalid)?;
    (number.to_string() == value)
        .then_some(number)
        .ok_or(Failure::Invalid)
}

fn folder_chats(conn: &Connection, id: &str, query: &str, cursor: Option<Cursor>) -> Result<Value> {
    let definitions = Definitions::read(conn)?;
    if !definitions.has(id) {
        return Err(Failure::Missing);
    }
    let term = query.trim().to_lowercase();
    let epoch: Option<String> = ch_db::get_setting(conn, MEMBERSHIP_EPOCH)?;
    let scope = revision(&json!([
        "local-folder-page-v1",
        id,
        definitions.revision,
        epoch,
        term
    ]));
    if cursor.as_ref().is_some_and(|cursor| cursor.scope != scope) {
        return Err(Failure::Conflict);
    }
    let mut statement = conn.prepare_cached(
        "SELECT c.id, COALESCE(c.pinned,0), c.last_message_at, COALESCE(c.title,c.chat_id), c.last_message_preview
         FROM folder_chat fc JOIN conversation c ON c.account_id=fc.account_id AND c.chat_id=fc.chat_id
         WHERE fc.folder_account_id='' AND fc.folder_id=?1 AND fc.source='local' AND c.is_gone=0
           AND (?2 IS NULL OR COALESCE(c.pinned,0)<?2 OR (COALESCE(c.pinned,0)=?2 AND (
                 (c.last_message_at IS ?3 AND c.id<?4)
                 OR (?3 IS NOT NULL AND (c.last_message_at<?3 OR c.last_message_at IS NULL)))))
         ORDER BY COALESCE(c.pinned,0) DESC, c.last_message_at DESC NULLS LAST, c.id DESC",
    ).map_err(ch_db::Error::from)?;
    let cursor = cursor.as_ref();
    let mut rows = statement
        .query(params![
            id,
            cursor.map(|c| c.pinned),
            cursor.and_then(|c| c.at),
            cursor.map(|c| c.id)
        ])
        .map_err(ch_db::Error::from)?;
    let mut keys = Vec::new();
    while let Some(row) = rows.next().map_err(ch_db::Error::from)? {
        let title: String = row.get(3).map_err(ch_db::Error::from)?;
        let preview: Option<String> = row.get(4).map_err(ch_db::Error::from)?;
        if !term.is_empty()
            && !title.to_lowercase().contains(&term)
            && !preview.is_some_and(|preview| preview.to_lowercase().contains(&term))
        {
            continue;
        }
        keys.push(Cursor {
            scope: scope.clone(),
            id: row.get(0).map_err(ch_db::Error::from)?,
            pinned: row.get(1).map_err(ch_db::Error::from)?,
            at: row.get(2).map_err(ch_db::Error::from)?,
        });
        if keys.len() > PAGE {
            break;
        }
    }
    let chats = keys
        .iter()
        .take(PAGE)
        .map(|key| ch_db::get_conversation_by_id(conn, key.id)?.ok_or(Failure::Conflict))
        .collect::<Result<Vec<_>>>()?;
    let projected = projection::cached_chats(conn, chats)?;
    let mut bytes = 1024;
    let mut items = Vec::new();
    for chat in projected {
        bytes += serde_json::to_vec(&chat)
            .map_err(|_| Failure::Internal)?
            .len()
            + 1;
        if bytes > PAGE_BYTES {
            break;
        }
        items.push(chat);
    }
    if items.is_empty() && !keys.is_empty() {
        return Err(Failure::Unsupported);
    }
    let next = (items.len() < keys.len()).then(|| keys[items.len() - 1].render());
    Ok(json!({"folderId":id,"items":items,"nextCursor":next}))
}

impl App {
    pub(crate) async fn list_local_folders(&self) -> Result<Value> {
        self.read(|db| {
            let snapshot = db
                .conn()
                .unchecked_transaction()
                .map_err(ch_db::Error::from)?;
            Ok(Definitions::read(&snapshot)?.view())
        })
        .await
    }

    pub(crate) async fn save_local_folders(
        &self,
        revision: String,
        mut folders: Vec<Edit>,
    ) -> Result<Value> {
        if !valid_revision(&revision) || folders.len() > MAX_FOLDERS {
            return Err(Failure::Invalid);
        }
        for folder in &mut folders {
            let name = folder.title.trim();
            if name.is_empty()
                || !valid_text(name, 128)
                || folder.id.as_deref().is_some_and(|id| !valid_id(id))
            {
                return Err(Failure::Invalid);
            }
            folder.title = name.to_owned();
        }
        let directory = (self._lock.clone(), self._demo.clone());
        let changes = self.changes.clone();
        self.core
            .ingest()
            .with_ingest(move |ingest| {
                let _directory = directory;
                let tx = ingest.db().transaction()?;
                let (view, changed) = save_definitions(&tx, &revision, folders)?;
                tx.commit().map_err(ch_db::Error::from)?;
                if changed {
                    let _ = changes.send(Invalidation::LocalFolders);
                }
                Ok(view)
            })
            .await?
    }

    pub(crate) async fn list_local_folder_chats(
        &self,
        folder: String,
        query: String,
        cursor: Option<String>,
    ) -> Result<Value> {
        if !valid_id(&folder)
            || !valid_text(&query, 256)
            || cursor.as_ref().is_some_and(|cursor| cursor.len() > 256)
        {
            return Err(Failure::Invalid);
        }
        let cursor = cursor.as_deref().map(Cursor::parse).transpose()?;
        self.read(move |db| {
            let snapshot = db
                .conn()
                .unchecked_transaction()
                .map_err(ch_db::Error::from)?;
            folder_chats(&snapshot, &folder, &query, cursor)
        })
        .await
    }

    pub(crate) async fn get_local_folder_membership(&self, thread: Thread) -> Result<Value> {
        if !valid_thread(&thread) {
            return Err(Failure::Invalid);
        }
        self.read(move |db| {
            let snapshot = db
                .conn()
                .unchecked_transaction()
                .map_err(ch_db::Error::from)?;
            let definitions = Definitions::read(&snapshot)?;
            Ok(membership_view(
                &thread,
                membership(&snapshot, &thread, &definitions)?,
            ))
        })
        .await
    }

    pub(crate) async fn set_local_folder_membership(
        &self,
        thread: Thread,
        folder: String,
        expected: String,
        member: bool,
    ) -> Result<Value> {
        if !valid_thread(&thread) || !valid_id(&folder) || !valid_revision(&expected) {
            return Err(Failure::Invalid);
        }
        let directory = (self._lock.clone(), self._demo.clone());
        let changes = self.changes.clone();
        self.core
            .ingest()
            .with_ingest(move |ingest| {
                let _directory = directory;
                let tx = ingest.db().transaction()?;
                let definitions = Definitions::read(&tx)?;
                let (current, folders) = membership(&tx, &thread, &definitions)?;
                if current != expected || !definitions.has(&folder) {
                    return Err(Failure::Conflict);
                }
                let changed = folders.contains(&folder) != member;
                let updated = if changed {
                    ch_db::set_folder_chat(
                        &tx,
                        "",
                        &folder,
                        &thread.account_id,
                        &thread.chat_id,
                        member,
                    )?;
                    changed_epoch(&tx, MEMBERSHIP_EPOCH)?;
                    membership(&tx, &thread, &definitions)?
                } else {
                    (current, folders)
                };
                tx.commit().map_err(ch_db::Error::from)?;
                if changed {
                    let _ = changes.send(Invalidation::LocalFolders);
                }
                Ok(membership_view(&thread, updated))
            })
            .await?
    }
}

#[cfg(test)]
#[path = "local_folders_tests.rs"]
mod tests;
