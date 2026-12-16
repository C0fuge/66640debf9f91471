//! MAX album members retain their actual message ID and their own cache identity.
use crate::wire::{Failure, Result};
use ch_db::{Db, rusqlite::{OptionalExtension, params}, types::{MediaFileRow, MessageRow}};
use ch_protocol::dto::Media;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Member {
    pub id: String,
    pub media: Media,
}

pub(crate) fn valid_id(id: &str) -> bool {
    let Some((kind, key)) = id.split_once(':') else { return false; };
    matches!(kind, "photo" | "video") && key.len() <= 20
        && key.parse::<i64>().is_ok_and(|number| number != 0 && number.to_string() == key)
}

pub(crate) fn members(message: &MessageRow) -> Option<Vec<Member>> {
    if message.is_deleted() || message.is_scheduled || message.message_id.starts_with("local:")
        || matches!(message.delivery.as_deref(), Some("sending" | "failed")) || message.media.is_some()
    {
        return None;
    }
    let raw = message.ext.as_ref()?.get("max")?.get("attachments")?;
    let rows = raw.as_array()?;
    if !(2..=10).contains(&rows.len()) { return None; }
    let parsed: Vec<Member> = serde_json::from_value(raw.clone()).ok()?;
    let mut ids = BTreeSet::new();
    for member in &parsed {
        let media = &member.media;
        if !valid_id(&member.id) || !ids.insert(member.id.as_str())
            || member.id.split_once(':')?.0 != media.kind.as_str()
            || media.path.is_some() || media.thumb_path.is_some()
            || media.waveform.is_some() || media.sticker.is_some()
            || media.title.is_some() || media.performer.is_some()
            || media.filename.as_ref().is_some_and(|s| s.len() > 1024)
            || media.mime.as_ref().is_some_and(|s| s.len() > 128)
        {
            return None;
        }
    }
    Some(parsed)
}

pub(crate) fn count(message: &MessageRow) -> Option<u64> {
    if message.is_deleted() || message.is_scheduled || message.media.is_some()
        || message.message_id.starts_with("local:") || matches!(message.delivery.as_deref(), Some("sending" | "failed"))
    {
        return None;
    }
    message.ext.as_ref()?.get("max")?.get("attachment_count")?.as_u64()
        .filter(|count| (2..=1000).contains(count))
}

pub(crate) fn selected(db: &Db, account: &str, message: &MessageRow, id: &str) -> Result<(Media, String)> {
    let member = members(message).ok_or(Failure::Conflict)?.into_iter()
        .find(|member| member.id == id).ok_or(Failure::Missing)?;
    let mut media = member.media;
    let kind = cache_kind(id, &media)?;
    media.path = cache_path(db, account, message.id, &kind)?;
    Ok((media, kind))
}

fn cache_kind(id: &str, media: &Media) -> Result<String> {
    let digest = Sha256::digest(serde_json::to_vec(&(id, media)).map_err(|_| Failure::Internal)?);
    Ok(format!("attachment:{digest:x}"))
}

fn cache_path(db: &Db, account: &str, row: i64, kind: &str) -> Result<Option<String>> {
    Ok(db.conn().query_row(
        "SELECT path FROM media_file WHERE account_id=?1 AND message_id=?2 AND kind=?3
         AND NOT EXISTS(SELECT 1 FROM settings WHERE key=?4||media_file.path)
         ORDER BY last_access_at DESC, path LIMIT 1",
        params![account, row, kind, ch_db::CACHE_EVICTION_SETTING_PREFIX], |r| r.get(0),
    ).optional().map_err(ch_db::Error::from)?)
}

pub(crate) fn save_cache_index(tx: &ch_db::Transaction<'_>, file: &MediaFileRow) -> Result<()> {
    let conflict: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM media_file WHERE path=?1
         AND (account_id IS NOT ?2 OR message_id IS NOT ?3 OR kind IS NOT ?4))",
        params![file.path, file.account_id, file.message_id, file.kind], |r| r.get(0),
    ).map_err(ch_db::Error::from)?;
    if conflict { return Err(Failure::Conflict); }
    ch_db::upsert_media_file(tx, file)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn message(attachments: serde_json::Value) -> MessageRow {
        MessageRow {
            message_id: "17".into(),
            ext: Some(serde_json::from_value(json!({"max":{"attachments":attachments}})).unwrap()),
            ..Default::default()
        }
    }

    #[test]
    fn album_is_ordered_and_rejects_an_invalid_member_as_a_whole() {
        let photo = json!({"id":"photo:-12","media":{"kind":"photo","width":640}});
        let video = json!({"id":"video:12","media":{"kind":"video","width":320}});
        let row = message(json!([photo, video]));
        let members = members(&row).unwrap();
        assert_eq!(members.iter().map(|member| member.id.as_str()).collect::<Vec<_>>(), ["photo:-12", "video:12"]);
        assert_ne!(cache_kind(&members[0].id, &members[0].media).unwrap(), cache_kind(&members[1].id, &members[1].media).unwrap());
        assert!(super::members(&message(json!([photo, photo]))).is_none());
        let mut leaked = video;
        leaked["media"]["path"] = json!("/private/media");
        assert!(super::members(&message(json!([photo, leaked]))).is_none());
        assert!(!valid_id("photo:012") && !valid_id("video:0") && !valid_id("photo:9223372036854775808"));
    }
}
