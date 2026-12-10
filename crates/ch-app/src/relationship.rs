//! Local relationship labels are attached to a person and shared by that person's handles.
use crate::{
    App,
    events::Invalidation,
    projection,
    wire::{Failure, Result},
};
use ch_core::runtime::{AccountStorageBinding, AccountStorageObservation};
use ch_db::{
    rusqlite::{Connection, params},
    types::{CategoryRow, HandleRow},
};
use ch_protocol::common::is_valid_id;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
};

const KEY: &str = "app.relationship_categories.v1";
const MAX_CATEGORIES: usize = 256;
const DEFAULT_CATEGORIES: [(&str, &str); 6] = [
    ("friends", "#22c55e"),
    ("buddies", "#14b8a6"),
    ("associates", "#3b82f6"),
    ("acquaintances", "#8b5cf6"),
    ("no label", "#94a3b8"),
    ("coworkers", "#f59e0b"),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Rule {
    #[default]
    Notify,
    Silent,
    Suppress,
}

#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct QuietHours {
    start: String,
    end: String,
}

impl QuietHours {
    fn valid(&self) -> bool {
        valid_time(&self.start) && valid_time(&self.end)
    }

    #[cfg(target_os = "linux")]
    fn contains(&self, time: &str) -> bool {
        in_quiet_span(&self.start, &self.end, time)
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn in_quiet_span(start: &str, end: &str, time: &str) -> bool {
    if start <= end {
        start <= time && time < end
    } else {
        time >= start || time < end
    }
}

pub(crate) fn valid_time(time: &str) -> bool {
    matches!(
        time.as_bytes(),
        [b'0'..=b'1', b'0'..=b'9', b':', b'0'..=b'5', b'0'..=b'9']
            | [b'2', b'0'..=b'3', b':', b'0'..=b'5', b'0'..=b'9']
    )
}

#[derive(Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Notification {
    rule: Rule,
    quiet_hours: Option<QuietHours>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Stored {
    revision: u64,
    last_id: i64,
    notifications: BTreeMap<i64, Notification>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct CategoryEdit {
    #[serde(deserialize_with = "Option::deserialize")]
    id: Option<String>,
    name: String,
    #[serde(deserialize_with = "Option::deserialize")]
    color: Option<String>,
    rule: Rule,
    #[serde(deserialize_with = "Option::deserialize")]
    quiet_hours: Option<QuietHours>,
}

impl CategoryEdit {
    fn validate(&mut self) -> Result<()> {
        self.name = self.name.trim().to_owned();
        if self.name.is_empty()
            || self.name.len() > 512
            || self.name.chars().count() > 128
            || self.name.chars().any(char::is_control)
            || self
                .color
                .as_deref()
                .is_some_and(|value| !valid_color(value))
            || self.quiet_hours.as_ref().is_some_and(|span| !span.valid())
        {
            return Err(Failure::Invalid);
        }
        Ok(())
    }
}

fn valid_color(value: &str) -> bool {
    value.len() == 7
        && value.starts_with('#')
        && value.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
}

fn revision(value: &str) -> Result<u64> {
    let n: u64 = value.parse().map_err(|_| Failure::Invalid)?;
    (n.to_string() == value)
        .then_some(n)
        .ok_or(Failure::Invalid)
}

fn category_id(value: &str) -> Result<i64> {
    let n: i64 = value.parse().map_err(|_| Failure::Invalid)?;
    (n > 0 && n.to_string() == value)
        .then_some(n)
        .ok_or(Failure::Invalid)
}

fn category_ids(values: &[String]) -> Result<BTreeSet<i64>> {
    if values.len() > MAX_CATEGORIES {
        return Err(Failure::Invalid);
    }
    let ids = values
        .iter()
        .map(|value| category_id(value))
        .collect::<Result<BTreeSet<_>>>()?;
    if ids.len() != values.len() {
        return Err(Failure::Invalid);
    }
    Ok(ids)
}

fn view(rows: &[CategoryRow], data: &Stored) -> Value {
    let categories = rows
        .iter()
        .map(|row| {
            let notification = data.notifications.get(&row.id).cloned().unwrap_or_default();
            json!({
                "id":row.id.to_string(),
                "name":row.name,
                "color":row.color.as_deref().filter(|value| valid_color(value)),
                "rule":notification.rule,
                "quietHours":notification.quiet_hours,
            })
        })
        .collect::<Vec<_>>();
    json!({"revision":data.revision.to_string(),"categories":categories})
}

fn load(conn: &Connection) -> Result<Option<Stored>> {
    Ok(ch_db::get_setting(conn, KEY)?)
}

// A restored or imported category row takes precedence over default labels.
// Remember an empty saved list so reopening does not recreate deleted labels.
fn read_or_seed_categories(db: &ch_db::Db) -> Result<Value> {
    let mut rows = ch_db::list_categories(db.conn())?;
    if let Some(data) = load(db.conn())? {
        return Ok(view(&rows, &data));
    }
    let mut data = Stored::default();
    let tx = db.transaction()?;
    if rows.is_empty() {
        for (index, (name, color)) in DEFAULT_CATEGORIES.into_iter().enumerate() {
            ch_db::create_category(&tx, name, Some(color), index as i64)?;
        }
        rows = ch_db::list_categories(&tx)?;
    }
    data.last_id = rows.iter().map(|row| row.id).max().unwrap_or(0);
    ch_db::set_setting(&tx, KEY, &data)?;
    tx.commit().map_err(ch_db::Error::from)?;
    Ok(view(&rows, &data))
}

// Category IDs are monotonically allocated, including across deletions. An old
// selection therefore cannot silently target a different label.
fn save_categories(conn: &Connection, expected: u64, edits: Vec<CategoryEdit>) -> Result<Value> {
    let current = ch_db::list_categories(conn)?;
    let mut data = load(conn)?.unwrap_or_default();
    if expected != data.revision {
        return Err(Failure::Conflict);
    }
    data.last_id = current
        .iter()
        .fold(data.last_id, |last, row| last.max(row.id));
    let mut ids = BTreeSet::new();
    let mut names = BTreeSet::new();
    let mut categories = Vec::with_capacity(edits.len());
    let mut notifications = BTreeMap::new();
    for (index, mut edit) in edits.into_iter().enumerate() {
        edit.validate()?;
        if !names.insert(edit.name.to_lowercase()) {
            return Err(Failure::Invalid);
        }
        let id = match edit.id.as_deref() {
            Some(id) => {
                let id = category_id(id)?;
                if !has_category(&current, id) {
                    return Err(Failure::Conflict);
                }
                id
            }
            None => {
                data.last_id = data.last_id.checked_add(1).ok_or(Failure::Internal)?;
                data.last_id
            }
        };
        if !ids.insert(id) {
            return Err(Failure::Invalid);
        }
        let notification = Notification {
            rule: edit.rule,
            quiet_hours: edit.quiet_hours,
        };
        if notification != Notification::default() {
            notifications.insert(id, notification);
        }
        categories.push(CategoryRow {
            id,
            name: edit.name,
            color: edit.color,
            sort_order: index as i64,
        });
    }

    // Free names held by deleted or renamed labels before applying renames.
    // The temporary names are inside the transaction and contain a byte the UI
    // refuses in category names, so rotations can preserve IDs and memberships.
    for old in &current {
        if let Some(new) = categories.iter().find(|row| row.id == old.id) {
            if old.name != new.name {
                let mut temporary = format!("\0{}", old.id);
                while current.iter().any(|row| row.name == temporary) {
                    temporary.push('\0');
                }
                ch_db::update_category(
                    conn,
                    old.id,
                    &temporary,
                    old.color.as_deref(),
                    old.sort_order,
                )?;
            }
        } else {
            ch_db::delete_category(conn, old.id)?;
        }
    }
    for row in &categories {
        if has_category(&current, row.id) {
            ch_db::update_category(
                conn,
                row.id,
                &row.name,
                row.color.as_deref(),
                row.sort_order,
            )?;
        } else {
            conn.execute(
                "INSERT INTO category(id,name,color,sort_order) VALUES (?1,?2,?3,?4)",
                params![row.id, row.name, row.color, row.sort_order],
            )
            .map_err(ch_db::Error::from)?;
        }
    }

    data.notifications = notifications;
    data.revision = data.revision.checked_add(1).ok_or(Failure::Internal)?;
    ch_db::set_setting(conn, KEY, &data)?;
    Ok(view(&categories, &data))
}

fn has_category(rows: &[CategoryRow], id: i64) -> bool {
    rows.iter().any(|row| row.id == id)
}

// One private key per actual Accounts owner. The observation keeps the old
// gate identity intact, so an equal row and a recycled allocation cannot
// make a previously read revision valid for a recreated account.
#[derive(Default)]
pub(crate) struct TargetKeys(Mutex<BTreeMap<String, TargetKey>>);

struct TargetKey {
    owner: AccountStorageObservation,
    bytes: [u8; 32],
}

impl TargetKeys {
    fn key(&self, owner: AccountStorageObservation) -> Result<[u8; 32]> {
        if owner.is_revoked() {
            return Err(Failure::Conflict);
        }
        let mut keys = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        keys.retain(|_, entry| !entry.owner.is_revoked());
        let account = owner.owner().account_id.clone();
        if let Some(key) = keys.get(&account).filter(|entry| entry.owner == owner) {
            return Ok(key.bytes);
        }
        let mut key = [0; 32];
        getrandom::fill(&mut key).map_err(|_| Failure::Internal)?;
        keys.insert(account, TargetKey { owner, bytes: key });
        Ok(key)
    }
}

#[derive(Serialize)]
enum Target {
    User(String),
    Chat(String),
}

impl Target {
    fn parse(user: Option<String>, chat: Option<String>) -> Result<Self> {
        match (user, chat) {
            (Some(user), None) if is_valid_id(&user) => Ok(Self::User(user)),
            (None, Some(chat)) if is_valid_id(&chat) => Ok(Self::Chat(chat)),
            _ => Err(Failure::Invalid),
        }
    }

    fn resolve(&self, conn: &Connection, account: &str) -> Result<Resolved> {
        let (user, name, chat_incarnation) = match self {
            Self::User(user) => (user.clone(), None, None),
            Self::Chat(id) => {
                let chat = ch_db::get_conversation(conn, account, id)?
                    .filter(|row| !row.is_gone)
                    .ok_or(Failure::Missing)?;
                if !matches!(chat.kind.as_str(), "dm" | "secret") {
                    return Err(Failure::Unsupported);
                }
                let incarnation = ch_db::history_generation(conn, chat.id)?.incarnation;
                (
                    chat.peer_user_id.ok_or(Failure::Missing)?,
                    chat.title,
                    Some(incarnation),
                )
            }
        };
        if !is_valid_id(&user) {
            return Err(Failure::Missing);
        }
        if let Some(handle) = ch_db::get_handle(conn, account, &user)? {
            return Ok(Resolved {
                handle,
                chat_incarnation,
            });
        }
        if chat_incarnation.is_none() {
            // An unmaterialized handle is eligible only when the local account
            // has seen the user in a message or the addressing row of a chat.
            let known: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM conversation WHERE account_id=?1 AND peer_user_id=?2
                         UNION ALL SELECT 1 FROM conversation AS c JOIN message AS m ON m.conversation_id=c.id
                         WHERE c.account_id=?1 AND m.sender_id=?2 AND m.deleted_at IS NULL)",
                params![account, user],
                |row| row.get(0),
            ).map_err(ch_db::Error::from)?;
            if !known {
                return Err(Failure::Missing);
            }
        }
        let handle = HandleRow {
            account_id: account.to_owned(),
            user_id: user,
            display_name: name,
            ..HandleRow::default()
        };
        Ok(Resolved {
            handle,
            chat_incarnation,
        })
    }
}

struct Resolved {
    handle: HandleRow,
    chat_incarnation: Option<i64>,
}

impl Resolved {
    fn revision(&self, conn: &Connection, target: &Target, key: &[u8; 32]) -> Result<String> {
        let handle = &self.handle;
        let person = handle
            .person_id
            .map(|id| {
                ch_db::get_person(conn, id)?
                    .map(|row| (id, row.created_at))
                    .ok_or(Failure::Conflict)
            })
            .transpose()?;
        let identity = serde_json::to_vec(&(
            target,
            self.chat_incarnation,
            &handle.user_id,
            handle.id,
            handle.first_seen_at,
            handle.is_deleted,
            person,
        ))
        .map_err(|_| Failure::Internal)?;
        let mut digest = Sha256::new();
        digest.update(identity);
        digest.update(key);
        Ok(format!("{:x}", digest.finalize()))
    }
}

fn check_binding(conn: &Connection, binding: &AccountStorageBinding) -> Result<()> {
    let owner = binding.owner();
    if binding.is_revoked()
        || !ch_db::get_account(conn, &owner.account_id)?.is_some_and(|row| {
            row.created_at == owner.created_at && row.plugin_id == owner.plugin_id
        })
    {
        return Err(Failure::Conflict);
    }
    Ok(())
}

fn person_ids(conn: &Connection, handle: &HandleRow) -> Result<BTreeSet<i64>> {
    let Some(person) = handle.person_id else {
        return Ok(BTreeSet::new());
    };
    Ok(ch_db::person_categories(conn, person)?
        .into_iter()
        .collect())
}

fn person_view(ids: &BTreeSet<i64>, revision: String) -> Value {
    json!({
        "categoryIds":ids.iter().map(ToString::to_string).collect::<Vec<_>>(),
        "targetRevision":revision,
    })
}

fn set_person(
    conn: &Connection,
    mut handle: HandleRow,
    expected: &BTreeSet<i64>,
    desired: &BTreeSet<i64>,
) -> Result<bool> {
    let current = person_ids(conn, &handle)?;
    if current != *expected {
        return Err(Failure::Conflict);
    }
    if current == *desired {
        return Ok(false);
    }
    let rows = ch_db::list_categories(conn)?;
    if !desired.iter().all(|id| has_category(&rows, *id)) {
        return Err(Failure::Conflict);
    }
    let person = if let Some(person) = handle.person_id {
        person
    } else {
        let person = ch_db::create_person(conn, handle.display_name.as_deref())?;
        if handle.id == 0 {
            handle.person_id = Some(person);
            handle.link_source = Some("manual".into());
            handle.first_seen_at = ch_db::now_millis();
            handle.last_seen_at = handle.first_seen_at;
            ch_db::insert_handle(conn, &handle)?;
        } else {
            ch_db::link_handle(conn, handle.id, Some(person), Some("manual"))?;
        }
        person
    };
    for id in current.difference(desired) {
        ch_db::set_person_category(conn, person, *id, false)?;
    }
    for id in desired.difference(&current) {
        ch_db::set_person_category(conn, person, *id, true)?;
    }
    Ok(true)
}

impl App {
    pub(crate) async fn list_relationship_categories(&self) -> Result<Value> {
        let directory = (self._lock.clone(), self._demo.clone());
        self.core
            .ingest()
            .with_ingest(move |ingest| {
                let _directory = directory;
                read_or_seed_categories(ingest.db())
            })
            .await?
    }

    pub(crate) async fn save_relationship_categories(
        &self,
        expected: String,
        categories: Vec<CategoryEdit>,
    ) -> Result<Value> {
        let expected = revision(&expected)?;
        if categories.len() > MAX_CATEGORIES {
            return Err(Failure::Invalid);
        }
        let directory = (self._lock.clone(), self._demo.clone());
        let changes = self.changes.clone();
        self.core
            .ingest()
            .with_ingest(move |ingest| {
                let _directory = directory;
                let tx = ingest.db().transaction()?;
                let result = save_categories(&tx, expected, categories)?;
                tx.commit().map_err(ch_db::Error::from)?;
                let _ = changes.send(Invalidation::RelationshipCategories);
                Ok(result)
            })
            .await?
    }

    pub(crate) async fn list_person_categories(
        &self,
        account: String,
        user: Option<String>,
        chat: Option<String>,
    ) -> Result<Value> {
        let target = Target::parse(user, chat)?;
        if !is_valid_id(&account) {
            return Err(Failure::Invalid);
        }
        let binding = self.core.accounts().storage_binding_for(&account).await?;
        let key = self.relationship_keys.key(binding.observation())?;
        self.read(move |db| {
            let tx = db
                .conn()
                .unchecked_transaction()
                .map_err(ch_db::Error::from)?;
            check_binding(&tx, &binding)?;
            let resolved = target.resolve(&tx, &account)?;
            let ids = person_ids(&tx, &resolved.handle)?;
            let revision = resolved.revision(&tx, &target, &key)?;
            check_binding(&tx, &binding)?;
            Ok(person_view(&ids, revision))
        })
        .await
    }

    pub(crate) async fn set_person_categories(
        &self,
        account: String,
        user: Option<String>,
        chat: Option<String>,
        expected: Vec<String>,
        expected_target_revision: String,
        desired: Vec<String>,
    ) -> Result<Value> {
        let target = Target::parse(user, chat)?;
        if expected_target_revision.len() != 64
            || !expected_target_revision
                .bytes()
                .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
        {
            return Err(Failure::Invalid);
        }
        let expected = category_ids(&expected)?;
        let desired = category_ids(&desired)?;
        if !is_valid_id(&account) {
            return Err(Failure::Invalid);
        }
        let binding = self.core.accounts().storage_binding_for(&account).await?;
        let key = self.relationship_keys.key(binding.observation())?;
        let directory = (self._lock.clone(), self._demo.clone());
        let changes = self.changes.clone();
        self.core
            .ingest()
            .with_ingest(move |ingest| {
                let _directory = directory;
                let tx = ingest.db().transaction()?;
                check_binding(&tx, &binding)?;
                let before = target.resolve(&tx, &account).map_err(|error| match error {
                    Failure::Missing | Failure::Unsupported => Failure::Conflict,
                    other => other,
                })?;
                if before.revision(&tx, &target, &key)? != expected_target_revision {
                    return Err(Failure::Conflict);
                }
                let changed = set_person(&tx, before.handle, &expected, &desired)?;
                let revision = target
                    .resolve(&tx, &account)?
                    .revision(&tx, &target, &key)?;
                check_binding(&tx, &binding)?;
                tx.commit().map_err(ch_db::Error::from)?;
                if changed {
                    let _ = changes.send(Invalidation::RelationshipCategories);
                }
                Ok(person_view(&desired, revision))
            })
            .await?
    }

    pub(crate) async fn list_relationship_chats(
        &self,
        account: String,
        archived: Option<bool>,
        category: String,
    ) -> Result<Value> {
        let category = category_id(&category)?;
        self.account(&account).await?;
        self.read(move |db| {
            let tx = db
                .conn()
                .unchecked_transaction()
                .map_err(ch_db::Error::from)?;
            if !has_category(&ch_db::list_categories(&tx)?, category) {
                return Err(Failure::Missing);
            }
            Ok(Value::Array(
                ch_db::list_conversations_in_category(&tx, &account, archived, category)?
                    .into_iter()
                    .map(projection::chat)
                    .collect(),
            ))
        })
        .await
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn notification_rule(
    conn: &Connection,
    chat: &ch_db::types::ConversationRow,
    now: &str,
    mention_exception: bool,
) -> Result<Rule> {
    let Some(peer) = chat.peer_user_id.as_deref() else {
        return Ok(Rule::Notify);
    };
    let Some(settings) = load(conn)? else {
        return Ok(Rule::Notify);
    };
    if settings.notifications.is_empty() {
        return Ok(Rule::Notify);
    }
    let Some(handle) = ch_db::get_handle(conn, &chat.account_id, peer)? else {
        return Ok(Rule::Notify);
    };
    let ids = person_ids(conn, &handle)?;
    let notifications = ids.iter().filter_map(|id| settings.notifications.get(id));
    // Explicit per-chat 'always' skips category rules, but quiet hours still apply.
    let rule = if chat.notify_override.as_deref() == Some("on") {
        Rule::Notify
    } else {
        // Unlike the legacy maximum-then-override policy, preserve a separate
        // category's explicit silent choice when a mention bypasses suppression.
        notifications
            .clone()
            .map(|notification| notification.rule)
            .filter(|rule| *rule != Rule::Suppress || !mention_exception)
            .max()
            .unwrap_or_default()
    };
    if rule != Rule::Notify {
        return Ok(rule);
    }
    Ok(if notifications
        .filter_map(|notification| notification.quiet_hours.as_ref())
        .any(|span| span.contains(now))
    {
        Rule::Silent
    } else {
        Rule::Notify
    })
}

#[cfg(test)]
#[path = "relationship_tests.rs"]
mod tests;
