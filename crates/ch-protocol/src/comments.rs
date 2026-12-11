//! Reviewed comments extend only the opted-in request or result. Wire syntax
//! carries no proof that an original post or discussion is still current.
use crate::{Id, group_create::RawMembers, methods::CommentReview};
use serde::{Deserialize, Deserializer, de::Error as _};
use serde_json::{Error, Result, value::RawValue};
use std::collections::BTreeSet;

pub(crate) fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 256
}

pub(crate) fn deserialize_id<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Id, D::Error> {
    let id = String::deserialize(d)?;
    if !valid_id(&id) {
        return Err(D::Error::custom("expected a bounded nonempty ID"));
    }
    Ok(id)
}

pub(crate) fn deserialize_review<'de, D: Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<CommentReview>, D::Error> {
    CommentReview::deserialize(d).map(Some)
}

pub(crate) fn deserialize_root<'de, D: Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<Id>, D::Error> {
    deserialize_id(d).map(Some)
}

fn field<'a>(members: &RawMembers<'a>, name: &str) -> Option<&'a RawValue> {
    members.0.iter().find(|(k, _)| k == name).map(|(_, v)| *v)
}

fn required<'a>(members: &RawMembers<'a>, name: &str) -> Result<&'a RawValue> {
    field(members, name).ok_or_else(|| Error::custom(format!("missing {name}")))
}

fn unique(members: &RawMembers<'_>) -> Result<()> {
    let mut keys = BTreeSet::new();
    if members.0.iter().any(|(key, _)| !keys.insert(key)) {
        return Err(Error::custom("duplicate member in reviewed comment object"));
    }
    Ok(())
}

fn contains(raw: &RawValue, member: &str) -> bool {
    serde_json::from_str::<RawMembers<'_>>(raw.get())
        .is_ok_and(|fields| field(&fields, member).is_some())
}

fn id(raw: &RawValue) -> Result<Id> {
    deserialize_id(&mut serde_json::Deserializer::from_str(raw.get()))
}

/// Deny-only selector for any original reviewed send, before collapsing JSON keys.
pub fn send_review_request_present(raw: &str) -> bool {
    serde_json::from_str::<RawMembers<'_>>(raw).is_ok_and(|fields| {
        fields.0.iter().any(|(k, v)| {
            k == "method"
                && serde_json::from_str::<String>(v.get()).is_ok_and(|m| m == "messages.send")
        }) && fields
            .0
            .iter()
            .any(|(k, v)| k == "params" && contains(v, "comment_review"))
    })
}

/// Validate the original framing and body of a request selected by `send_review_request_present`.
pub fn validate_send_review_request(raw: &str) -> Result<()> {
    let fields = serde_json::from_str::<RawMembers<'_>>(raw)?;
    unique(&fields)?;
    if field(&fields, "result").is_some() || field(&fields, "error").is_some() {
        return Err(Error::custom("ambiguous original comment request"));
    }
    validate_send_params(required(&fields, "params")?.get())
}

/// Validate the original reviewed send pair. Ordinary sends retain the broad wire rules.
pub fn validate_send_params(raw: &str) -> Result<()> {
    let fields = serde_json::from_str::<RawMembers<'_>>(raw)?;
    if let Some(review) = field(&fields, "comment_review") {
        unique(&fields)?;
        serde_json::from_str::<CommentReview>(review.get())?;
        id(required(&fields, "comment_to")?)?;
    }
    Ok(())
}

/// Validate discussion metadata in an original `replies.list` result object.
/// The legacy result with no root field retains its previous shape.
pub fn validate_replies_list_result(raw: &str) -> Result<()> {
    let fields = serde_json::from_str::<RawMembers<'_>>(raw)?;
    if let Some(root) = field(&fields, "thread_root_message_id") {
        unique(&fields)?;
        id(root)?;
        id(required(&fields, "thread_chat_id")?)?;
    }
    Ok(())
}

/// Reject ambiguous original response ancestry whenever any result declares a discussion root.
/// Run this on a response already correlated to `replies.list`, before collapsing it to a value.
pub fn validate_replies_list_response(raw: &str) -> Result<()> {
    let fields = serde_json::from_str::<RawMembers<'_>>(raw)?;
    if fields
        .0
        .iter()
        .any(|(k, v)| k == "result" && contains(v, "thread_root_message_id"))
    {
        unique(&fields)?;
        if field(&fields, "error").is_some() || field(&fields, "method").is_some() {
            return Err(Error::custom("ambiguous original replies response"));
        }
        validate_replies_list_result(required(&fields, "result")?.get())?;
    }
    Ok(())
}
