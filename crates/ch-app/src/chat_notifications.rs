//! Cached whole-chat desktop notification exceptions. No connector calls.
use crate::{
    App, Invalidation,
    relationship::check_binding,
    wire::{Failure, Result, Thread},
};
use ch_core::runtime::AccountStorageBinding;
use ch_db::rusqlite::{Connection, params};
use ch_protocol::common::is_valid_id;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const PAGE: usize = 100;
// Matches the Unicode whitespace removed by the legacy sound setter.
const SOUND_WHITESPACE: &str = "\t\n\u{b}\u{c}\r\u{1c}\u{1d}\u{1e}\u{1f} \u{85}\u{a0}\u{1680}\u{2000}\u{2001}\u{2002}\u{2003}\u{2004}\u{2005}\u{2006}\u{2007}\u{2008}\u{2009}\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}";

#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Mode {
    Default,
    Always,
    Never,
}
impl Mode {
    pub(crate) fn from_stored(value: Option<&str>) -> Self {
        match value {
            Some("on") => Self::Always,
            Some("off") => Self::Never,
            _ => Self::Default,
        }
    }

    fn stored(self) -> Option<&'static str> {
        match self {
            Self::Default => None,
            Self::Always => Some("on"),
            Self::Never => Some("off"),
        }
    }
}

pub(crate) fn mute_in_effect(muted: Option<bool>, until: Option<i64>, now: i64) -> bool {
    until.map_or(muted == Some(true), |end| end > now)
}

struct Lineage {
    row_id: i64,
    created: i64,
    incarnation: i64,
}

struct Chat {
    lineage: Lineage,
    mode: Mode,
    sound: Option<String>,
    wallpaper: Option<String>,
}

pub(crate) fn validated(thread: &Thread) -> Result<()> {
    if thread.topic_id.is_some()
        || !is_valid_id(&thread.account_id)
        || !is_valid_id(&thread.chat_id)
        || thread.chat_id.starts_with("local:")
    {
        return Err(Failure::Invalid);
    }
    Ok(())
}

fn read_chat(conn: &Connection, thread: &Thread, owner: &AccountStorageBinding) -> Result<Chat> {
    check_binding(conn, owner)?;
    if !matches!(owner.owner().plugin_id.as_str(), "telegram" | "max") {
        return Err(Failure::Unsupported);
    }
    let row = ch_db::get_conversation(conn, &thread.account_id, &thread.chat_id)?
        .filter(|row| !row.is_gone)
        .ok_or(Failure::Missing)?;
    let identity = ch_db::history_generation(conn, row.id)?;
    Ok(Chat {
        lineage: Lineage {
            row_id: row.id,
            created: row.created_at,
            incarnation: identity.incarnation,
        },
        mode: Mode::from_stored(row.notify_override.as_deref()),
        sound: row.notify_sound,
        wallpaper: row.wallpaper,
    })
}

enum RevisionScope<'a> {
    Mode,
    Sound(Option<&'a str>),
    Wallpaper { legacy: Option<&'a str>, version: i64 },
}

fn scope_revision(
    thread: &Thread,
    owner: &AccountStorageBinding,
    key: &[u8; 32],
    lineage: &Lineage,
    scope: RevisionScope<'_>,
) -> Result<String> {
    let identity = serde_json::to_vec(&(
        thread,
        &owner.owner().plugin_id,
        owner.owner().created_at,
        lineage.row_id,
        lineage.created,
        lineage.incarnation,
    ))
    .map_err(|_| Failure::Internal)?;
    let mut digest = Sha256::new();
    match scope {
        RevisionScope::Mode => digest.update(b"chat-notification-mode-v1"),
        RevisionScope::Sound(sound) => {
            digest.update(b"chat-notification-sound-v1");
            digest.update(serde_json::to_vec(&sound).map_err(|_| Failure::Internal)?);
        }
        RevisionScope::Wallpaper { legacy, version } => {
            digest.update(b"chat-wallpaper-v1");
            digest.update(serde_json::to_vec(&(legacy, version)).map_err(|_| Failure::Internal)?);
        }
    }
    digest.update(identity);
    digest.update(key);
    Ok(format!("{:x}", digest.finalize()))
}

pub(crate) fn valid_revision(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
}

fn apply_mode(
    tx: &ch_db::rusqlite::Transaction<'_>,
    thread: &Thread,
    owner: &AccountStorageBinding,
    key: &[u8; 32],
    expected_revision: &str,
    expected: Mode,
    desired: Mode,
) -> Result<(bool, String)> {
    let current = read_chat(tx, thread, owner).map_err(|error| match error {
        Failure::Missing | Failure::Unsupported => Failure::Conflict,
        other => other,
    })?;
    let revision = scope_revision(thread, owner, key, &current.lineage, RevisionScope::Mode)?;
    if revision != expected_revision || current.mode != expected {
        return Err(Failure::Conflict);
    }
    if current.mode == desired {
        return Ok((false, revision));
    }
    let count = tx
        .execute(
            "UPDATE conversation SET notify_override=?1
         WHERE id=?2 AND account_id=?3 AND chat_id=?4 AND is_gone=0",
            params![
                desired.stored(),
                current.lineage.row_id,
                thread.account_id,
                thread.chat_id
            ],
        )
        .map_err(ch_db::Error::from)?;
    if count != 1 {
        return Err(Failure::Conflict);
    }
    Ok((true, revision))
}

impl App {
    pub(crate) async fn chat_notification_mode(&self, thread: Thread) -> Result<Value> {
        validated(&thread)?;
        let owner = self
            .core
            .accounts()
            .storage_binding_for(&thread.account_id)
            .await?;
        let key = self.relationship_keys.key(owner.observation())?;
        self.read(move |db| {
            let tx = db
                .conn()
                .unchecked_transaction()
                .map_err(ch_db::Error::from)?;
            let chat = read_chat(&tx, &thread, &owner)?;
            let revision = scope_revision(&thread, &owner, &key, &chat.lineage, RevisionScope::Mode)?;
            check_binding(&tx, &owner)?;
            Ok(json!({"thread":thread,"mode":chat.mode,"revision":revision}))
        })
        .await
    }

    pub(crate) async fn set_chat_notification_mode(
        &self,
        thread: Thread,
        mode: Mode,
        expected: Mode,
        expected_revision: String,
    ) -> Result<Value> {
        validated(&thread)?;
        if !valid_revision(&expected_revision) {
            return Err(Failure::Invalid);
        }
        let owner = self
            .core
            .accounts()
            .storage_binding_for(&thread.account_id)
            .await?;
        if !matches!(owner.owner().plugin_id.as_str(), "telegram" | "max") {
            return Err(Failure::Unsupported);
        }
        let key = self.relationship_keys.key(owner.observation())?;
        let directory = (self._lock.clone(), self._demo.clone());
        let changes = self.changes.clone();
        let stop = self.stop.clone();
        self.core
            .ingest()
            .with_ingest(move |ingest| {
                let _directory = directory;
                if stop.is_cancelled() {
                    return Err(Failure::Unavailable);
                }
                let tx = ingest.db().transaction()?;
                let (changed, revision) = apply_mode(
                    &tx,
                    &thread,
                    &owner,
                    &key,
                    &expected_revision,
                    expected,
                    mode,
                )?;
                check_binding(&tx, &owner)?;
                if stop.is_cancelled() {
                    return Err(Failure::Unavailable);
                }
                tx.commit().map_err(ch_db::Error::from)?;
                if changed {
                    let _ = changes.send(Invalidation::ChatNotificationModeChanged {
                        account_id: thread.account_id.clone(),
                        chat_id: thread.chat_id.clone(),
                    });
                }
                Ok(json!({"thread":thread,"mode":mode,"revision":revision}))
            })
            .await?
    }

    pub(crate) async fn chat_notification_exceptions(
        &self,
        cursor: Option<String>,
    ) -> Result<Value> {
        let cursor = cursor.as_deref().map(Cursor::parse).transpose()?;
        self.read(move |db| {
            let now = ch_db::now_millis();
            Ok(exceptions(db.conn(), cursor, now)?)
        })
        .await
    }
}

#[derive(Clone, Copy)]
struct Cursor {
    at: Option<i64>,
    row_id: i64,
}
impl Cursor {
    fn parse(value: &str) -> Result<Self> {
        if value.len() > 41 {
            return Err(Failure::Invalid);
        }
        let (at, id) = value.split_once(':').ok_or(Failure::Invalid)?;
        let at = if at == "none" {
            None
        } else {
            Some(canonical_i64(at)?)
        };
        let row_id = canonical_i64(id)?;
        if row_id <= 0 {
            return Err(Failure::Invalid);
        }
        Ok(Self { at, row_id })
    }

    fn render(self) -> String {
        let at = self.at.map_or_else(|| "none".into(), |n| n.to_string());
        format!("{at}:{}", self.row_id)
    }
}
pub(crate) fn valid_cursor(value: Option<&str>) -> bool {
    value.is_none_or(|cursor| Cursor::parse(cursor).is_ok())
}
fn canonical_i64(value: &str) -> Result<i64> {
    let parsed = value.parse::<i64>().map_err(|_| Failure::Invalid)?;
    (parsed.to_string() == value)
        .then_some(parsed)
        .ok_or(Failure::Invalid)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    thread: Thread,
    title: String,
    mode: Mode,
    muted: bool,
    custom_sound: bool,
}

fn exceptions(conn: &Connection, cursor: Option<Cursor>, now: i64) -> ch_db::Result<Value> {
    // Limit only the exact exception set. Otherwise expired mutes could fill
    // a page and hide a valid exception even though none of them is displayed.
    let mut statement = conn.prepare_cached(
        "SELECT c.id,c.last_message_at,c.account_id,c.chat_id,substr(c.title,1,512),
                c.notify_override,c.muted,c.mute_until,
                COALESCE(length(trim(c.notify_sound,?5)),0)>0
         FROM conversation c JOIN account a ON a.account_id=c.account_id
         WHERE c.is_gone=0 AND a.plugin_id IN ('telegram','max') AND c.chat_id NOT LIKE 'local:%'
           AND (c.notify_override IN ('on','off') OR COALESCE(length(trim(c.notify_sound,?5)),0)>0
                OR c.mute_until>?1 OR (c.muted=1 AND c.mute_until IS NULL))
           AND (?2 IS NULL OR (c.last_message_at IS ?3 AND c.id<?2)
                OR (?3 IS NOT NULL AND (c.last_message_at<?3 OR c.last_message_at IS NULL)))
         ORDER BY c.last_message_at DESC NULLS LAST,c.id DESC LIMIT ?4",
    )?;
    let rows = statement
        .query_map(
            params![
                now,
                cursor.map(|c| c.row_id),
                cursor.and_then(|c| c.at),
                (PAGE + 1) as i64,
                SOUND_WHITESPACE
            ],
            |row| {
                let chat_id: String = row.get(3)?;
                let title = row
                    .get::<_, Option<String>>(4)?
                    .filter(|title| !title.trim().is_empty())
                    .unwrap_or_else(|| chat_id.clone());
                let mode = row.get::<_, Option<String>>(5)?;
                Ok((
                    Cursor {
                        row_id: row.get(0)?,
                        at: row.get(1)?,
                    },
                    Item {
                        thread: Thread {
                            account_id: row.get(2)?,
                            chat_id,
                            topic_id: None,
                        },
                        title,
                        mode: Mode::from_stored(mode.as_deref()),
                        muted: mute_in_effect(row.get(6)?, row.get(7)?, now),
                        custom_sound: row.get(8)?,
                    },
                ))
            },
        )?
        .collect::<ch_db::rusqlite::Result<Vec<_>>>()?;
    let next = if rows.len() > PAGE {
        Some(rows[PAGE - 1].0.render())
    } else {
        None
    };
    let items = rows
        .into_iter()
        .take(PAGE)
        .map(|(_, item)| item)
        .collect::<Vec<_>>();
    let mut result = json!({"items":items});
    if let Some(cursor) = next {
        result["nextCursor"] = json!(cursor);
    }
    Ok(result)
}

#[path = "chat_notification_sound.rs"]
mod sound;
#[path = "chat_wallpaper.rs"]
pub(crate) mod wallpaper;
#[cfg(target_os = "linux")]
pub(crate) use sound::valid_sound_file;

#[cfg(test)]
#[path = "chat_notifications_tests.rs"]
pub(crate) mod tests;
