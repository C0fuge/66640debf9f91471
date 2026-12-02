//! API1.9 pure creation wire validation. A valid JSON body or code pair proves
//! neither original request correlation nor sender/task settlement. Future Host
//! consumers must retain private original-request evidence; these DTOs grant none.
#![allow(missing_docs)]
use crate::{Capabilities, ErrorCode, Flag, RequestId};
use serde::{Deserialize, Serialize};

pub const MAX_PREVIEW_BYTES: usize = 131_072;
pub const MAX_PREVIEW_FRAME_BYTES: usize = MAX_PREVIEW_BYTES + 4096;
pub const MAX_REFUSAL_ERROR_BYTES: usize = 4096;
pub const MAX_REFUSAL_FRAME_BYTES: usize = 8192;
pub const MAX_TEXT_BYTES: usize = 32768;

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

fn safe_text(value: &str, max: usize) -> Result<(), &'static str> {
    if value.trim().is_empty()
        || value.len() > max
        || value.chars().any(|c| {
            c.is_control()
                || matches!(c,
        '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
    {
        return Err("unsafe, blank or oversized text");
    }
    Ok(())
}
fn title(value: &str) -> Result<(), &'static str> {
    safe_text(value, MAX_TEXT_BYTES)?;
    if value.encode_utf16().count() > 128 {
        return Err("title exceeds 128 UTF-16 units");
    }
    Ok(())
}
fn id(value: &str) -> Result<(), &'static str> {
    // IDs stay opaque at the protocol boundary. Native validates canonical account/user IDs.
    if value.is_empty() || value.len() > 256 {
        return Err("ID outside byte bounds");
    }
    Ok(())
}
fn wire_id(value: &RequestId) -> Result<(), &'static str> {
    match value {
        RequestId::Number(_) => Ok(()),
        RequestId::String(s) => id(s),
    }
}
contract!(
    GroupPreviewCreateParams,
    PreviewParamsWire {
        account_id: String,
        title: String,
        user_id: String,
    }
);
impl GroupPreviewCreateParams {
    pub fn validate(&self) -> Result<(), &'static str> {
        id(&self.account_id)?;
        title(&self.title)?;
        id(&self.user_id)
    }
}
contract!(GroupPreviewCreateResult, PreviewResultWire {
    title: String, user_id: String,
    #[serde(deserialize_with = "nullable")]
    user_label: Option<String>,
    #[serde(deserialize_with = "nullable")]
    kind: Option<String>,
    #[serde(deserialize_with = "nullable")]
    auto_delete_seconds: Option<i32>,
    can_create: bool,
});
impl GroupPreviewCreateResult {
    pub fn validate(&self) -> Result<(), &'static str> {
        title(&self.title)?;
        id(&self.user_id)?;
        if let Some(label) = &self.user_label {
            safe_text(label, MAX_TEXT_BYTES)?;
        }
        if self.kind.as_deref().is_some_and(|k| k != "basicGroup")
            || self.auto_delete_seconds.is_some_and(|n| n < 0)
        {
            return Err("unsupported kind or TTL");
        }
        if self.can_create
            && (self.user_label.is_none()
                || self.kind.is_none()
                || self.auto_delete_seconds.is_none())
        {
            return Err("true eligibility requires complete supported observations");
        }
        Ok(())
    }
    /// Pure intent comparison; the actual Native proof remains private and mandatory.
    pub fn validate_intent(&self, params: &GroupPreviewCreateParams) -> Result<(), &'static str> {
        self.validate()?;
        params.validate()?;
        if self.title != params.title || self.user_id != params.user_id {
            return Err("preview intent differs");
        }
        Ok(())
    }
}
contract!(
    GroupCreateDetail,
    DetailWire {
        version: i64,
        outcome: String,
        basis: String,
        retry_safe: bool,
    }
);
impl GroupCreateDetail {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.version != 1
            || self.outcome != "not_created"
            || !matches!(self.basis.as_str(), "not_dispatched" | "telegram_rejected")
            || self.retry_safe
        {
            return Err("invalid creation refusal detail");
        }
        Ok(())
    }
}
contract!(
    GroupCreateRefusalData,
    RefusalDataWire {
        code: ErrorCode,
        group_create: GroupCreateDetail
    }
);
impl GroupCreateRefusalData {
    pub fn validate(&self) -> Result<(), &'static str> {
        self.group_create.validate()?;
        let allowed = match self.group_create.basis.as_str() {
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
    GroupCreateRefusalError,
    RefusalErrorWire {
        code: i64,
        message: String,
        data: GroupCreateRefusalData
    }
);
impl GroupCreateRefusalError {
    pub fn validate(&self) -> Result<(), &'static str> {
        self.data.validate()?;
        safe_text(&self.message, 256)?;
        if self.code != self.data.code.numeric() {
            return Err("numeric/string code mismatch");
        }
        Ok(())
    }
}
contract!(
    GroupPreviewCreateRequest,
    PreviewRequestWire {
        jsonrpc: String,
        id: RequestId,
        method: String,
        params: GroupPreviewCreateParams,
    }
);
impl GroupPreviewCreateRequest {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.jsonrpc != "2.0" || self.method != "group.preview_create" {
            return Err("wrong request identity");
        }
        wire_id(&self.id)?;
        self.params.validate()
    }
}
contract!(
    GroupPreviewCreateResponse,
    PreviewResponseWire {
        jsonrpc: String,
        id: RequestId,
        result: GroupPreviewCreateResult,
    }
);
impl GroupPreviewCreateResponse {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.jsonrpc != "2.0" {
            return Err("wrong JSON-RPC version");
        }
        wire_id(&self.id)?;
        self.result.validate()
    }
}
contract!(
    GroupCreateRefusalResponse,
    RefusalResponseWire {
        jsonrpc: String,
        id: RequestId,
        error: GroupCreateRefusalError,
    }
);
impl GroupCreateRefusalResponse {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.jsonrpc != "2.0" {
            return Err("wrong JSON-RPC version");
        }
        wire_id(&self.id)?;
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
pub fn decode_preview_params(raw: &str) -> Result<GroupPreviewCreateParams, serde_json::Error> {
    bounded_decode(raw, MAX_PREVIEW_BYTES)
}
pub fn decode_preview_result(raw: &str) -> Result<GroupPreviewCreateResult, serde_json::Error> {
    bounded_decode(raw, MAX_PREVIEW_BYTES)
}
pub fn decode_refusal_error(raw: &str) -> Result<GroupCreateRefusalError, serde_json::Error> {
    bounded_decode(raw, MAX_REFUSAL_ERROR_BYTES)
}

/// Original members, including duplicate decoded keys and original nested values.
/// Future Native opt-in can inspect raw presence before frozen optional decoding.
/// Parsing is pure and must never be treated as request ownership or settlement.
pub struct RawMembers<'a>(pub Vec<(String, &'a serde_json::value::RawValue)>);
impl<'de> Deserialize<'de> for RawMembers<'de> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = RawMembers<'de>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("JSON object")
            }
            fn visit_map<M: serde::de::MapAccess<'de>>(
                self,
                mut map: M,
            ) -> Result<Self::Value, M::Error> {
                let mut fields = Vec::new();
                while let Some(field) = map.next_entry()? {
                    fields.push(field);
                }
                Ok(RawMembers(fields))
            }
        }
        d.deserialize_map(Visitor)
    }
}
/// Recover a borrowed member's exact span including surrounding JSON whitespace.
pub fn member_span<'a>(frame: &'a str, value: &'a serde_json::value::RawValue) -> Option<&'a str> {
    let mut start = (value.get().as_ptr() as usize).checked_sub(frame.as_ptr() as usize)?;
    let mut end = start.checked_add(value.get().len())?;
    if end > frame.len() || frame.get(start..end)? != value.get() {
        return None;
    }
    while start > 0 && matches!(frame.as_bytes()[start - 1], b' ' | b'\t' | b'\r' | b'\n') {
        start -= 1;
    }
    while end < frame.len() && matches!(frame.as_bytes()[end], b' ' | b'\t' | b'\r' | b'\n') {
        end += 1;
    }
    frame.get(start..end)
}
fn envelope_body(
    raw: &str,
    key: &str,
    frame_cap: usize,
    body_cap: usize,
) -> Result<(), serde_json::Error> {
    let members: RawMembers<'_> = bounded_decode(raw, frame_cap)?;
    let body = members
        .0
        .iter()
        .find(|(k, _)| k == key)
        .and_then(|(_, v)| member_span(raw, v));
    if body.is_none_or(|s| s.len() > body_cap) {
        return Err(<serde_json::Error as serde::de::Error>::custom(
            "missing or oversized original body",
        ));
    }
    Ok(())
}
pub fn decode_preview_request(raw: &str) -> Result<GroupPreviewCreateRequest, serde_json::Error> {
    envelope_body(raw, "params", MAX_PREVIEW_FRAME_BYTES, MAX_PREVIEW_BYTES)?;
    bounded_decode(raw, MAX_PREVIEW_FRAME_BYTES)
}
pub fn decode_preview_response(raw: &str) -> Result<GroupPreviewCreateResponse, serde_json::Error> {
    envelope_body(raw, "result", MAX_PREVIEW_FRAME_BYTES, MAX_PREVIEW_BYTES)?;
    bounded_decode(raw, MAX_PREVIEW_FRAME_BYTES)
}
/// Matches syntax only. The returned DTO is serializable and is NEVER settled evidence.
pub fn decode_refusal_response(raw: &str) -> Result<GroupCreateRefusalResponse, serde_json::Error> {
    envelope_body(
        raw,
        "error",
        MAX_REFUSAL_FRAME_BYTES,
        MAX_REFUSAL_ERROR_BYTES,
    )?;
    bounded_decode(raw, MAX_REFUSAL_FRAME_BYTES)
}
/// Pure declaration compatibility, not actual handler identity, ownership or proof.
/// Consumers must pass the original initialize API, plugin advertisement, immutable
/// capabilities and registered identities, and retain all actual runtime checks.
pub fn declarations_supported(
    initialize_api: &str,
    plugin_api: &str,
    caps: &Capabilities,
    methods: &[&str],
) -> bool {
    [initialize_api, plugin_api]
        .iter()
        .all(|s| crate::ApiVersion::parse(s).is_ok_and(|v| v.major == 1 && v.minor >= 9))
        && [
            "contacts.list",
            "chat.get",
            "group.create",
            "group.create.preview",
        ]
        .iter()
        .all(|key| matches!(caps.get(key), Some(Flag::Bool(true))))
        && [
            "contacts.list",
            "chats.get",
            "group.create",
            "group.preview_create",
        ]
        .iter()
        .all(|name| methods.contains(name))
}

impl GroupCreateRefusalError {
    /// Typed positive syntax matcher against a locally fixed safe message. This
    /// cannot recover raw duplicates and cannot establish runtime provenance.
    pub fn matches_message(&self, expected_message: &str) -> bool {
        self.validate().is_ok()
            && safe_text(expected_message, 256).is_ok()
            && self.message == expected_message
    }
}
impl GroupCreateRefusalResponse {
    /// Typed envelope syntax only, never actual pending-request correlation.
    pub fn matches_message(&self, expected_message: &str) -> bool {
        self.validate().is_ok() && self.error.matches_message(expected_message)
    }
}
/// Strict original raw error syntax plus a locally fixed safe message.
/// The result remains a serializable DTO, never a settled refusal reference.
pub fn match_refusal_error(raw: &str, expected_message: &str) -> Option<GroupCreateRefusalError> {
    decode_refusal_error(raw)
        .ok()
        .filter(|v| v.matches_message(expected_message))
}
/// Strict original raw response syntax plus a locally fixed safe message.
/// No payload ID, DTO equality or match result establishes original correlation.
pub fn match_refusal_response(
    raw: &str,
    expected_message: &str,
) -> Option<GroupCreateRefusalResponse> {
    decode_refusal_response(raw)
        .ok()
        .filter(|v| v.matches_message(expected_message))
}
