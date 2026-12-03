//! API1.11 original clear-history syntax only. Serializable values establish no
//! original read correlation, private proof, eligibility, dispatch or settlement.
#![allow(missing_docs)]
pub use crate::group_create::RawMembers;
use crate::{Capabilities, Flag};
use serde::{Deserialize, Serialize};

pub const MAX_BYTES: usize = 131_072;
pub const MAX_FRAME_BYTES: usize = MAX_BYTES + 4096;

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
fn opaque_id(v: &str) -> bool {
    !v.trim().is_empty() && v.len() <= 256
}
pub fn canonical_chat_id(v: &str) -> bool {
    let digits = v.strip_prefix('-').unwrap_or(v);
    !digits.is_empty()
        && !digits.starts_with('0')
        && digits.bytes().all(|b| b.is_ascii_digit())
        && v.parse::<i64>().is_ok_and(|n| n != 0)
}
pub fn canonical_boundary_id(v: &str) -> bool {
    !v.is_empty()
        && !v.starts_with('0')
        && v.bytes().all(|b| b.is_ascii_digit())
        && v.parse::<i32>().is_ok_and(|n| n > 0)
}
fn proof(v: &str) -> bool {
    v.len() == 64
        && v.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn safe_label(v: &str) -> bool {
    !v.trim().is_empty()
        && v.len() <= 32768
        && !v.chars().any(|c| {
            c.is_control()
                || matches!(c,
        '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}
contract!(
    ClearHistoryReview,
    ReviewWire {
        proof_id: String,
        read_id: i64,
        boundary_id: String
    }
);
impl ClearHistoryReview {
    pub fn validate(&self) -> Result<(), &'static str> {
        if proof(&self.proof_id) && self.read_id > 0 && canonical_boundary_id(&self.boundary_id) {
            Ok(())
        } else {
            Err("invalid original review tuple")
        }
    }
}
contract!(
    ClearHistoryAck,
    AckWire {
        version: i64,
        proof_id: String,
        read_id: i64,
        boundary_id: String
    }
);
impl ClearHistoryAck {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.version != 1 {
            return Err("unsupported clear version");
        }
        ClearHistoryReview {
            proof_id: self.proof_id.clone(),
            read_id: self.read_id,
            boundary_id: self.boundary_id.clone(),
        }
        .validate()
    }
}
contract!(ClearHistoryProfileParams, ParamsWire {
    account_id: String, chat_id: String, revoke: bool,
    #[serde(deserialize_with = "nullable")] topic_id: Option<String>,
    review: ClearHistoryReview
});
impl ClearHistoryProfileParams {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !opaque_id(&self.account_id)
            || !canonical_chat_id(&self.chat_id)
            || self.revoke
            || self.topic_id.is_some()
        {
            return Err("unsupported clear profile input");
        }
        self.review.validate()
    }
}
contract!(
    ClearHistoryProfileResult,
    ResultWire {
        clear_history: ClearHistoryAck
    }
);
impl ClearHistoryProfileResult {
    pub fn validate(&self) -> Result<(), &'static str> {
        self.clear_history.validate()
    }
}
contract!(ClearHistoryReadParams, ReadParamsWire {
    account_id: String, chat_id: String,
    #[serde(deserialize_with = "nullable")] topic_id: Option<String>
});
impl ClearHistoryReadParams {
    pub fn validate(&self) -> Result<(), &'static str> {
        if opaque_id(&self.account_id)
            && canonical_chat_id(&self.chat_id)
            && self.topic_id.is_none()
        {
            Ok(())
        } else {
            Err("unsupported original read syntax")
        }
    }
}
contract!(ClearHistoryMetadata, MetadataWire {
    version: i64, can_clear: bool,
    #[serde(deserialize_with = "nullable")] kind: Option<String>,
    #[serde(deserialize_with = "nullable")] boundary_id: Option<String>,
    #[serde(deserialize_with = "nullable")] peer_label: Option<String>,
    #[serde(deserialize_with = "nullable")] proof_id: Option<String>,
    #[serde(deserialize_with = "nullable")] read_id: Option<i64>
});
impl ClearHistoryMetadata {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.version != 1 {
            return Err("unsupported clear version");
        }
        let valid = if self.can_clear {
            matches!(self.kind.as_deref(), Some("dm" | "basicGroup"))
                && self
                    .boundary_id
                    .as_deref()
                    .is_some_and(canonical_boundary_id)
                && self.peer_label.as_deref().is_some_and(safe_label)
                && self.proof_id.as_deref().is_some_and(proof)
                && self.read_id.is_some_and(|n| n > 0)
        } else {
            self.kind.is_none()
                && self.boundary_id.is_none()
                && self.peer_label.is_none()
                && self.proof_id.is_none()
                && self.read_id.is_none()
        };
        if valid {
            Ok(())
        } else {
            Err("incoherent clear metadata matrix")
        }
    }
}
contract!(
    ClearHistoryCapabilityParams,
    CapabilityWire {
        revoke: bool,
        review_profile: i64
    }
);
impl ClearHistoryCapabilityParams {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !self.revoke && self.review_profile == 1 {
            Ok(())
        } else {
            Err("unsupported clear declaration")
        }
    }
}
macro_rules! request {
    ($name:ident,$wire:ident,$params:ty,$method:literal) => {
        contract!(
            $name,
            $wire {
                jsonrpc: String,
                id: i64,
                method: String,
                params: $params
            }
        );
        impl $name {
            pub fn validate(&self) -> Result<(), &'static str> {
                if self.jsonrpc != "2.0" || self.id <= 0 || self.method != $method {
                    return Err("invalid original request envelope");
                }
                self.params.validate()
            }
        }
    };
}
request!(
    ClearHistoryProfileRequest,
    ProfileRequestWire,
    ClearHistoryProfileParams,
    "chats.clear_history"
);
request!(
    ClearHistoryReadRequest,
    ReadRequestWire,
    ClearHistoryReadParams,
    "chats.get"
);
contract!(
    ClearHistoryProfileResponse,
    ProfileResponseWire {
        jsonrpc: String,
        id: i64,
        result: ClearHistoryProfileResult
    }
);
impl ClearHistoryProfileResponse {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.jsonrpc != "2.0" || self.id <= 0 {
            return Err("invalid original response envelope");
        }
        self.result.validate()
    }
}
fn bad(message: &'static str) -> serde_json::Error {
    <serde_json::Error as serde::de::Error>::custom(message)
}
fn decode<'a, T: Deserialize<'a>>(raw: &'a str, cap: usize) -> Result<T, serde_json::Error> {
    if raw.len() > cap {
        return Err(bad("clear JSON exceeds byte cap"));
    }
    serde_json::from_str(raw)
}
macro_rules! decoder {
    ($fn:ident,$ty:ty,$cap:ident) => {
        pub fn $fn(raw: &str) -> Result<$ty, serde_json::Error> {
            decode(raw, $cap)
        }
    };
}
decoder!(decode_profile_params, ClearHistoryProfileParams, MAX_BYTES);
decoder!(decode_profile_result, ClearHistoryProfileResult, MAX_BYTES);
decoder!(decode_read_params, ClearHistoryReadParams, MAX_BYTES);
decoder!(decode_metadata, ClearHistoryMetadata, MAX_BYTES);
decoder!(decode_capability, ClearHistoryCapabilityParams, MAX_BYTES);
pub fn decode_profile_request(raw: &str) -> Result<ClearHistoryProfileRequest, serde_json::Error> {
    let fields: RawMembers<'_> = decode(raw, MAX_FRAME_BYTES)?;
    let bodies: Vec<_> = fields.0.iter().filter(|(k, _)| k == "params").collect();
    if bodies.len() != 1
        || crate::group_create::member_span(raw, bodies[0].1).is_none_or(|v| v.len() > MAX_BYTES)
    {
        return Err(bad("missing or oversized original clear body"));
    }
    decode(raw, MAX_FRAME_BYTES)
}
pub fn decode_read_request(raw: &str) -> Result<ClearHistoryReadRequest, serde_json::Error> {
    let fields: RawMembers<'_> = decode(raw, MAX_FRAME_BYTES)?;
    let bodies: Vec<_> = fields.0.iter().filter(|(k, _)| k == "params").collect();
    if bodies.len() != 1
        || crate::group_create::member_span(raw, bodies[0].1).is_none_or(|v| v.len() > MAX_BYTES)
    {
        return Err(bad("missing or oversized original clear body"));
    }
    decode(raw, MAX_FRAME_BYTES)
}
pub fn decode_profile_response(
    raw: &str,
) -> Result<ClearHistoryProfileResponse, serde_json::Error> {
    let fields: RawMembers<'_> = decode(raw, MAX_FRAME_BYTES)?;
    let bodies: Vec<_> = fields.0.iter().filter(|(k, _)| k == "result").collect();
    if bodies.len() != 1
        || crate::group_create::member_span(raw, bodies[0].1).is_none_or(|v| v.len() > MAX_BYTES)
    {
        return Err(bad("missing or oversized original clear body"));
    }
    decode(raw, MAX_FRAME_BYTES)
}

/// Inspect every original params object; a later duplicate cannot hide a profile.
pub fn profile_request_present(raw: &str) -> bool {
    let Ok(fields) = serde_json::from_str::<RawMembers<'_>>(raw) else {
        return false;
    };
    fields.0.iter().any(|(k, v)| {
        k == "method"
            && serde_json::from_str::<String>(v.get()).is_ok_and(|m| m == "chats.clear_history")
    }) && fields
        .0
        .iter()
        .filter(|(k, _)| k == "params")
        .any(|(_, v)| {
            serde_json::from_str::<RawMembers<'_>>(v.get())
                .is_ok_and(|p| p.0.iter().any(|(k, _)| k == "review"))
        })
}
/// Extract one named original member. Ancestors are checked before map collapse.
fn member<'a>(raw: &'a str, key: &str) -> Result<Option<&'a str>, serde_json::Error> {
    let fields: RawMembers<'_> = serde_json::from_str(raw)?;
    let values: Vec<_> = fields.0.iter().filter(|(k, _)| k == key).collect();
    if values.len() > 1 {
        return Err(bad("duplicate clear metadata ancestor"));
    }
    Ok(values.first().map(|(_, v)| (*v).get()))
}
/// Validate present metadata before Conversation.ext projection. Other namespaces
/// stay open. Missing metadata means unsupported, never an actionable false value.
pub fn decode_read_result_metadata(
    raw: &str,
) -> Result<Option<ClearHistoryMetadata>, serde_json::Error> {
    let mut current = raw;
    for key in ["conversation", "ext", "telegram", "clear_history"] {
        let Some(next) = member(current, key)? else {
            return Ok(None);
        };
        if next == "null" && key != "clear_history" {
            return Ok(None);
        }
        if next == "null" && key != "clear_history" {
            return Ok(None);
        }
        current = next;
    }
    decode_metadata(current).map(Some)
}
/// Validate the strict original read envelope and compare only scalar read IDs.
/// Matching IDs do not establish original owner/run or private proof authority.
pub fn decode_read_response_metadata(
    raw: &str,
    expected_read_id: i64,
) -> Result<Option<ClearHistoryMetadata>, serde_json::Error> {
    let fields: RawMembers<'_> = decode(raw, MAX_FRAME_BYTES)?;
    if fields.0.len() != 3 {
        return Err(bad("invalid original read response"));
    }
    let version = member(raw, "jsonrpc")?.ok_or_else(|| bad("missing version"))?;
    let id = member(raw, "id")?.ok_or_else(|| bad("missing ID"))?;
    let result = member(raw, "result")?.ok_or_else(|| bad("missing result"))?;
    if serde_json::from_str::<String>(version)? != "2.0"
        || expected_read_id <= 0
        || serde_json::from_str::<i64>(id)? != expected_read_id
    {
        return Err(bad("wrong original read ID"));
    }
    let metadata = decode_read_result_metadata(result)?;
    if metadata
        .as_ref()
        .is_some_and(|v| v.can_clear && v.read_id != Some(expected_read_id))
    {
        return Err(bad("metadata read ID mismatch"));
    }
    Ok(metadata)
}
/// Pure declaration compatibility, never runtime activation or permission.
pub fn declarations_supported(
    initialize_api: &str,
    plugin_api: &str,
    caps: &Capabilities,
    methods: &[&str],
) -> bool {
    [initialize_api, plugin_api]
        .iter()
        .all(|v| crate::ApiVersion::parse(v).is_ok_and(|v| v.major == 1 && v.minor >= 11))
        && matches!(caps.get("chat.get"), Some(Flag::Bool(true)))
        && matches!(caps.get("chat.clear"),Some(Flag::Params(p)) if serde_json::from_value::<ClearHistoryCapabilityParams>(serde_json::Value::Object(p.clone())).is_ok())
        && ["chats.get", "chats.clear_history"]
            .iter()
            .all(|m| methods.contains(m))
}

/// Additive typed field on the broad open result; generic Empty is unchanged.
pub fn validate_optional_result(raw: &str) -> Result<(), serde_json::Error> {
    if let Some(value) = member(raw, "clear_history")? {
        if value != "null" {
            let _: ClearHistoryAck = decode(value, MAX_BYTES)?;
        }
    }
    Ok(())
}
/// Scalar correlation syntax only; private original request ownership is separate.
pub fn decode_matching_profile_response(
    raw: &str,
    final_id: i64,
    review: &ClearHistoryReview,
) -> Result<ClearHistoryProfileResponse, serde_json::Error> {
    let value = decode_profile_response(raw)?;
    review.validate().map_err(bad)?;
    let ack = &value.result.clear_history;
    if final_id <= 0
        || value.id != final_id
        || ack.proof_id != review.proof_id
        || ack.read_id != review.read_id
        || ack.boundary_id != review.boundary_id
    {
        return Err(bad("original clear tuple or final ID mismatch"));
    }
    Ok(value)
}
