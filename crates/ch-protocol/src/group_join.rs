//! API1.10 pure join wire validation. Syntax never proves original-request
//! ownership, Native eligibility, actual dispatch or settled refusal. Consumers
//! retain private original runtime evidence independently of these serializable DTOs.
#![allow(missing_docs)]
pub use crate::group_create::{RawMembers, member_span};
use crate::{Capabilities, ErrorCode, Flag};
use serde::{Deserialize, Serialize};

pub const MAX_PREVIEW_BYTES: usize = 131_072;
pub const MAX_PREVIEW_FRAME_BYTES: usize = MAX_PREVIEW_BYTES + 4096;
pub const MAX_REFUSAL_ERROR_BYTES: usize = 4096;
pub const MAX_REFUSAL_FRAME_BYTES: usize = 8192;
pub const MAX_TEXT_BYTES: usize = 32768;
pub const MAX_LINK_BYTES: usize = 2048;
pub const REFUSAL_MESSAGE: &str = "This action did not join the group.";

macro_rules! contract {
    ($name:ident, $raw:ident { $($(#[$attr:meta])* $field:ident: $ty:ty),* $(,)? }) => {
        #[derive(Debug, Clone, PartialEq)]
        pub struct $name { $(pub $field: $ty),* }
        #[derive(Serialize, Deserialize)]
        #[serde(deny_unknown_fields)]
        struct $raw { $($(#[$attr])* $field: $ty),* }
        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let raw = $raw::deserialize(d)?;
                let value = Self { $($field: raw.$field),* };
                value.validate().map_err(serde::de::Error::custom)?;
                Ok(value)
            }
        }
        impl Serialize for $name {
            #[allow(clippy::clone_on_copy)]
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                self.validate().map_err(serde::ser::Error::custom)?;
                $raw { $($field: self.$field.clone()),* }.serialize(s)
            }
        }
    };
}

fn nullable<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d)
}

fn safe_text(value: &str, blank: bool) -> Result<(), &'static str> {
    if value.len() > MAX_TEXT_BYTES || (!blank && value.trim().is_empty())
        || value.chars().any(|c| c.is_control() || matches!(c,
            '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')) {
        return Err("unsafe, blank or oversized text");
    }
    Ok(())
}
/// Exact ASCII input only. Never trims, decodes, normalizes, fetches or imports.
pub fn invite_hash(link: &str) -> Result<&str, &'static str> {
    if link.len() > MAX_LINK_BYTES {
        return Err("invite exceeds byte bound");
    }
    let hash = link
        .strip_prefix("https://t.me/+")
        .or_else(|| link.strip_prefix("https://t.me/joinchat/"))
        .ok_or("unsupported literal invite")?;
    if hash.is_empty()
        || !hash
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return Err("unsupported literal invite");
    }
    Ok(hash)
}
pub fn max_invite_link(link: &str) -> bool {
    link.len() <= MAX_LINK_BYTES && link.strip_prefix("https://max.ru/join/").is_some_and(|token| {
        !token.is_empty() && token.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b,b'_'|b'-'))
    })
}
pub fn canonical_max_chat_id(value: &str) -> bool {
    value.parse::<i64>().is_ok_and(|n| n!=0 && n.to_string()==value)
}
/// Canonical decimal PeerChannel marking for a positive signed64 channel ID.
pub fn canonical_channel_id(value: &str) -> bool {
    let Some(digits) = value.strip_prefix('-') else {
        return false;
    };
    !digits.is_empty()
        && !digits.starts_with('0')
        && digits.bytes().all(|b| b.is_ascii_digit())
        && digits
            .parse::<i128>()
            .is_ok_and(|n| (1..=i128::from(i64::MAX)).contains(&(n - 1_000_000_000_000)))
}
contract!(
    GroupPreviewJoinByLinkParams,
    PreviewParamsWire {
        account_id: String,
        link: String
    }
);
impl GroupPreviewJoinByLinkParams {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.account_id.is_empty() || self.account_id.len() > 256 {
            return Err("account ID outside byte bound");
        }
        if max_invite_link(&self.link) {Ok(())} else {invite_hash(&self.link).map(drop)}
    }
}
/// Closed final input for this profile; the frozen broad DTO stays open.
pub type GroupJoinByLinkProfileParams = GroupPreviewJoinByLinkParams;
contract!(GroupPreviewJoinByLinkResult, PreviewResultWire {
    #[serde(deserialize_with = "nullable")] chat_id: Option<String>,
    #[serde(deserialize_with = "nullable")] title: Option<String>,
    #[serde(deserialize_with = "nullable")] about: Option<String>,
    #[serde(deserialize_with = "nullable")] kind: Option<String>,
    state: String, can_join: bool,
});
impl GroupPreviewJoinByLinkResult {
    pub fn validate(&self) -> Result<(), &'static str> {
        if let Some(v) = &self.title {
            safe_text(v, self.state == "unavailable")?;
        }
        if let Some(v) = &self.about {
            safe_text(v, true)?;
        }
        match self.state.as_str() {
            "eligible" | "already_member"
                if self.can_join == (self.state == "eligible")
                    && self.chat_id.as_deref().is_some_and(|id| match self.kind.as_deref() {
                        Some("supergroup") => canonical_channel_id(id),
                        Some("basicGroup"|"broadcast") => canonical_max_chat_id(id),
                        _ => false,
                    })
                    && self.title.is_some()
                    && self.about.is_some() =>
            {
                Ok(())
            }
            "unavailable" if !self.can_join && self.chat_id.is_none() && self.kind.is_none() => {
                Ok(())
            }
            _ => Err("incoherent join preview"),
        }
    }
}
// Strict success syntax only, never join ACK/readback or actual settlement evidence.
contract!(
    GroupJoinByLinkProfileResult,
    ProfileResultWire {
        chat_id: String,
        pending: bool
    }
);
impl GroupJoinByLinkProfileResult {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.pending || !canonical_channel_id(&self.chat_id) {
            return Err("unsupported join success");
        }
        Ok(())
    }
}
contract!(MaxGroupJoinResult, MaxResultWire { chat_id: String, pending: bool });
impl MaxGroupJoinResult {
    pub fn validate(&self)->Result<(), &'static str> {
        canonical_max_chat_id(&self.chat_id).then_some(()).ok_or("invalid MAX joined chat ID")
    }
}
contract!(
    GroupJoinDetail,
    DetailWire {
        version: i64,
        outcome: String,
        basis: String,
        retry_safe: bool
    }
);
impl GroupJoinDetail {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.version != 1
            || self.outcome != "not_performed"
            || !matches!(self.basis.as_str(), "not_dispatched" | "telegram_rejected")
            || self.retry_safe
        {
            return Err("invalid join refusal detail");
        }
        Ok(())
    }
}
contract!(
    GroupJoinRefusalData,
    RefusalDataWire {
        code: ErrorCode,
        group_join: GroupJoinDetail
    }
);
impl GroupJoinRefusalData {
    pub fn validate(&self) -> Result<(), &'static str> {
        self.group_join.validate()?;
        let allowed = match self.group_join.basis.as_str() {
            "not_dispatched" => matches!(
                self.code,
                ErrorCode::InvalidParams
                    | ErrorCode::NotSupported
                    | ErrorCode::AuthRequired
                    | ErrorCode::Unavailable
            ),
            "telegram_rejected" => {
                matches!(self.code, ErrorCode::InvalidParams | ErrorCode::Forbidden)
            }
            _ => false,
        };
        if !allowed {
            return Err("code not allowed for refusal basis");
        }
        Ok(())
    }
}
contract!(
    GroupJoinRefusalError,
    RefusalErrorWire {
        code: i64,
        message: String,
        data: GroupJoinRefusalData
    }
);
impl GroupJoinRefusalError {
    pub fn validate(&self) -> Result<(), &'static str> {
        self.data.validate()?;
        if self.message != REFUSAL_MESSAGE || self.code != self.data.code.numeric() {
            return Err("invalid fixed message or numeric/string code pair");
        }
        Ok(())
    }
}
fn wire_id(value: i64) -> Result<(), &'static str> {
    if value <= 0 {
        return Err("expected positive signed64 request ID");
    }
    Ok(())
}
contract!(
    GroupPreviewJoinByLinkRequest,
    PreviewRequestWire {
        jsonrpc: String,
        id: i64,
        method: String,
        params: GroupPreviewJoinByLinkParams,
    }
);
impl GroupPreviewJoinByLinkRequest {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.jsonrpc != "2.0" || self.method != "group.preview_join_by_link" {
            return Err("wrong request identity");
        }
        wire_id(self.id)?;
        self.params.validate()
    }
}
contract!(
    GroupJoinByLinkProfileRequest,
    ProfileRequestWire {
        jsonrpc: String,
        id: i64,
        method: String,
        params: GroupJoinByLinkProfileParams,
    }
);
impl GroupJoinByLinkProfileRequest {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.jsonrpc != "2.0" || self.method != "group.join_by_link" {
            return Err("wrong request identity");
        }
        wire_id(self.id)?;
        self.params.validate()
    }
}
contract!(
    GroupPreviewJoinByLinkResponse,
    PreviewResponseWire {
        jsonrpc: String,
        id: i64,
        result: GroupPreviewJoinByLinkResult,
    }
);
impl GroupPreviewJoinByLinkResponse {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.jsonrpc != "2.0" {
            return Err("wrong JSON-RPC version");
        }
        wire_id(self.id)?;
        self.result.validate()
    }
}
contract!(
    GroupJoinByLinkProfileResponse,
    ProfileResponseWire {
        jsonrpc: String,
        id: i64,
        result: GroupJoinByLinkProfileResult,
    }
);
impl GroupJoinByLinkProfileResponse {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.jsonrpc != "2.0" {
            return Err("wrong JSON-RPC version");
        }
        wire_id(self.id)?;
        self.result.validate()
    }
}
contract!(
    GroupJoinRefusalResponse,
    RefusalResponseWire {
        jsonrpc: String,
        id: i64,
        error: GroupJoinRefusalError,
    }
);
impl GroupJoinRefusalResponse {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.jsonrpc != "2.0" {
            return Err("wrong JSON-RPC version");
        }
        wire_id(self.id)?;
        self.error.validate()
    }
}
fn bounded_decode<'a, T: Deserialize<'a>>(
    raw: &'a str,
    cap: usize,
) -> Result<T, serde_json::Error> {
    if raw.len() > cap {
        return Err(<serde_json::Error as serde::de::Error>::custom(
            "raw JSON exceeds byte cap",
        ));
    }
    serde_json::from_str(raw)
}
fn envelope_body(
    raw: &str,
    key: &str,
    frame_cap: usize,
    body_cap: usize,
) -> Result<(), serde_json::Error> {
    let members: RawMembers<'_> = bounded_decode(raw, frame_cap)?;
    let bodies: Vec<_> = members.0.iter().filter(|(k, _)| k == key).collect();
    if bodies.len() != 1 || member_span(raw, bodies[0].1).is_none_or(|s| s.len() > body_cap) {
        return Err(<serde_json::Error as serde::de::Error>::custom(
            "missing or oversized original body",
        ));
    }
    Ok(())
}
pub fn decode_preview_params(raw: &str) -> Result<GroupPreviewJoinByLinkParams, serde_json::Error> {
    bounded_decode(raw, MAX_PREVIEW_BYTES)
}
pub fn decode_profile_params(raw: &str) -> Result<GroupJoinByLinkProfileParams, serde_json::Error> {
    decode_preview_params(raw)
}
pub fn decode_preview_result(raw: &str) -> Result<GroupPreviewJoinByLinkResult, serde_json::Error> {
    bounded_decode(raw, MAX_PREVIEW_BYTES)
}
pub fn decode_profile_result(raw: &str) -> Result<GroupJoinByLinkProfileResult, serde_json::Error> {
    bounded_decode(raw, MAX_PREVIEW_BYTES)
}
pub fn decode_max_result(raw: &str) -> Result<MaxGroupJoinResult, serde_json::Error> {
    bounded_decode(raw, MAX_PREVIEW_BYTES)
}
pub fn decode_refusal_error(raw: &str) -> Result<GroupJoinRefusalError, serde_json::Error> {
    bounded_decode(raw, MAX_REFUSAL_ERROR_BYTES)
}
macro_rules! envelope_decoder {
    ($name:ident, $ty:ty, $key:literal, $frame:ident, $body:ident) => {
        pub fn $name(raw: &str) -> Result<$ty, serde_json::Error> {
            envelope_body(raw, $key, $frame, $body)?;
            bounded_decode(raw, $frame)
        }
    };
}
envelope_decoder!(
    decode_preview_request,
    GroupPreviewJoinByLinkRequest,
    "params",
    MAX_PREVIEW_FRAME_BYTES,
    MAX_PREVIEW_BYTES
);
envelope_decoder!(
    decode_profile_request,
    GroupJoinByLinkProfileRequest,
    "params",
    MAX_PREVIEW_FRAME_BYTES,
    MAX_PREVIEW_BYTES
);
envelope_decoder!(
    decode_preview_response,
    GroupPreviewJoinByLinkResponse,
    "result",
    MAX_PREVIEW_FRAME_BYTES,
    MAX_PREVIEW_BYTES
);
envelope_decoder!(
    decode_profile_response,
    GroupJoinByLinkProfileResponse,
    "result",
    MAX_PREVIEW_FRAME_BYTES,
    MAX_PREVIEW_BYTES
);
envelope_decoder!(
    decode_refusal_response,
    GroupJoinRefusalResponse,
    "error",
    MAX_REFUSAL_FRAME_BYTES,
    MAX_REFUSAL_ERROR_BYTES
);
/// Closed original raw syntax only. A payload ID cannot establish correlation.
pub fn match_refusal_error(raw: &str) -> Option<GroupJoinRefusalError> {
    decode_refusal_error(raw).ok()
}
pub fn match_refusal_response(raw: &str) -> Option<GroupJoinRefusalResponse> {
    decode_refusal_response(raw).ok()
}
/// Pure declaration compatibility only. Caller pins original runtime identities.
pub fn declarations_supported(
    initialize_api: &str,
    plugin_api: &str,
    caps: &Capabilities,
    methods: &[&str],
) -> bool {
    declarations_supported_for(initialize_api,plugin_api,caps,methods,"telegram")
}
pub fn declarations_supported_for(initialize_api:&str,plugin_api:&str,caps:&Capabilities,methods:&[&str],plugin:&str)->bool {
    let max=plugin=="max";
    [initialize_api, plugin_api]
        .iter()
        .all(|s| crate::ApiVersion::parse(s).is_ok_and(|v| v.major == 1 && v.minor >= if max {17} else {10}))
        && [
            "chat.get",
            "group.join_by_link.preview",
        ]
        .iter()
        .all(|key| matches!(caps.get(key), Some(Flag::Bool(true))))
        && if max {
            matches!(caps.get("group.join_by_link"),Some(Flag::Params(params)) if params.len()==1 && params.get("review_profile").and_then(serde_json::Value::as_i64)==Some(2))
        }else{matches!(caps.get("group.join_by_link"),Some(Flag::Bool(true)))}
        && [
            "chats.get",
            "group.join_by_link",
            "group.preview_join_by_link",
        ]
        .iter()
        .all(|name| methods.contains(name))
}
