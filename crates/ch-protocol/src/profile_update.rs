//! API1.12 reviewed own-profile syntax. These values establish no original
//! owner, native proof, publication, acknowledgement or actual-work settlement.
#![allow(missing_docs)]
use crate::{Capabilities, ErrorCode, Flag, dto::Profile};
use serde::{Deserialize, Serialize};

pub const MAX_BYTES: usize = 131_072;
pub const MAX_FRAME_BYTES: usize = MAX_BYTES + 4096;
pub const MAX_ERROR_BYTES: usize = 4096;
pub const MAX_ERROR_FRAME_BYTES: usize = 8192;
pub const MAX_TEXT_BYTES: usize = 32768;
pub const METADATA_NAMESPACES: [&str; 2] = ["telegram", "max"];

macro_rules! contract {
    ($name:ident,$raw:ident {$($(#[$attr:meta])* $field:ident:$ty:ty),* $(,)?}) => {
        #[derive(Debug,Clone,PartialEq)]
        pub struct $name {$(pub $field:$ty),*}
        #[derive(Serialize,Deserialize)]
        #[serde(deny_unknown_fields)]
        struct $raw {$($(#[$attr])* $field:$ty),*}
        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D:serde::Deserializer<'de>>(d:D)->Result<Self,D::Error> {
                let raw=$raw::deserialize(d)?;let value=Self {$($field:raw.$field),*};
                value.validate().map_err(serde::de::Error::custom)?;Ok(value)
            }
        }
        impl Serialize for $name {
            #[allow(clippy::clone_on_copy)]
            fn serialize<S:serde::Serializer>(&self,s:S)->Result<S::Ok,S::Error> {
                self.validate().map_err(serde::ser::Error::custom)?;
                $raw {$($field:self.$field.clone()),*}.serialize(s)
            }
        }
    };
}
fn nullable<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    Option::<T>::deserialize(d)
}
fn present_text<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    String::deserialize(d).map(Some)
}
fn proof(v: &str) -> bool {
    v.len() == 64
        && v.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn account(v: &str) -> bool {
    !v.is_empty() && v.len() <= 256 && !v.contains('\0')
}
pub fn canonical_user_id(v: &str) -> bool {
    !v.starts_with('0')
        && !v.is_empty()
        && v.bytes().all(|b| b.is_ascii_digit())
        && v.parse::<i64>().is_ok_and(|n| n > 0)
}
fn text(v: &str, bytes: usize) -> bool {
    v.len() <= bytes && !v.contains('\0')
}
fn change(v: &str, units: usize, first: bool) -> bool {
    text(v, MAX_TEXT_BYTES) && v.encode_utf16().count() <= units && (!first || !v.trim().is_empty())
}
contract!(
    ProfileUpdateFields,
    FieldsWire {
        first_name: String,
        last_name: String,
        bio: String
    }
);
impl ProfileUpdateFields {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !self.first_name.trim().is_empty()
            && [&self.first_name, &self.last_name, &self.bio]
                .iter()
                .all(|v| text(v, MAX_TEXT_BYTES))
        {
            Ok(())
        } else {
            Err("invalid complete own fields")
        }
    }
}
contract!(
    ProfileUpdateReview,
    ReviewWire {
        proof_id: String,
        read_id: i64
    }
);
impl ProfileUpdateReview {
    pub fn validate(&self) -> Result<(), &'static str> {
        if proof(&self.proof_id) && self.read_id > 0 {
            Ok(())
        } else {
            Err("invalid original profile tuple")
        }
    }
}
contract!(
    ProfileUpdateAck,
    AckWire {
        version: i64,
        proof_id: String,
        read_id: i64
    }
);
impl ProfileUpdateAck {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.version != 1 {
            return Err("unsupported profile update version");
        }
        ProfileUpdateReview {
            proof_id: self.proof_id.clone(),
            read_id: self.read_id,
        }
        .validate()
    }
}
contract!(
    ProfileUpdateReadParams,
    ReadParamsWire { account_id: String }
);
impl ProfileUpdateReadParams {
    pub fn validate(&self) -> Result<(), &'static str> {
        if account(&self.account_id) {
            Ok(())
        } else {
            Err("invalid account ID")
        }
    }
}
contract!(ProfileUpdateProfileParams,ParamsWire {
    account_id:String,review:ProfileUpdateReview,
    #[serde(default,deserialize_with="present_text",skip_serializing_if="Option::is_none")] first_name:Option<String>,
    #[serde(default,deserialize_with="present_text",skip_serializing_if="Option::is_none")] last_name:Option<String>,
    #[serde(default,deserialize_with="present_text",skip_serializing_if="Option::is_none")] bio:Option<String>
});
impl ProfileUpdateProfileParams {
    pub fn validate(&self) -> Result<(), &'static str> {
        self.review.validate()?;
        if !account(&self.account_id)
            || [&self.first_name, &self.last_name, &self.bio]
                .iter()
                .all(|v| v.is_none())
            || self
                .first_name
                .as_ref()
                .is_some_and(|v| !change(v, 64, true))
            || self
                .last_name
                .as_ref()
                .is_some_and(|v| !change(v, 64, false))
            || self.bio.as_ref().is_some_and(|v| !change(v, 70, false))
        {
            return Err("unsupported reviewed profile input");
        }
        Ok(())
    }
}
contract!(ProfileUpdateMetadata,MetadataWire {
    version:i64,can_edit:bool,
    #[serde(deserialize_with="nullable")] proof_id:Option<String>,
    #[serde(deserialize_with="nullable")] read_id:Option<i64>,
    #[serde(deserialize_with="nullable")] fields:Option<ProfileUpdateFields>
});
impl ProfileUpdateMetadata {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.version != 1 {
            return Err("unsupported profile update version");
        }
        if self.can_edit {
            if !self.proof_id.as_deref().is_some_and(proof) || !self.read_id.is_some_and(|v| v > 0)
            {
                return Err("missing original profile tuple");
            }
            self.fields
                .as_ref()
                .ok_or("missing complete fields")?
                .validate()
        } else if self.proof_id.is_none() && self.read_id.is_none() && self.fields.is_none() {
            Ok(())
        } else {
            Err("incoherent unavailable profile metadata")
        }
    }
}
contract!(ProfileUpdateCapabilityParams,CapabilityWire {review_profile:i64,fields:Vec<String>});
impl ProfileUpdateCapabilityParams {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.review_profile == 1 && self.fields == ["first_name", "last_name", "bio"] {
            Ok(())
        } else {
            Err("unsupported own edit declaration")
        }
    }
}
contract!(
    ProfileUpdateDetail,
    DetailWire {
        version: i64,
        proof_id: String,
        read_id: i64,
        phase: String,
        retry_safe: bool
    }
);
impl ProfileUpdateDetail {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.version != 1
            || self.retry_safe
            || !matches!(self.phase.as_str(), "before_remote" | "server_refused")
        {
            return Err("invalid profile refusal detail");
        }
        ProfileUpdateReview {
            proof_id: self.proof_id.clone(),
            read_id: self.read_id,
        }
        .validate()
    }
}
contract!(
    ProfileUpdateProfileResult,
    ResultWire {
        profile: Profile,
        profile_update: ProfileUpdateAck
    }
);
impl ProfileUpdateProfileResult {
    pub fn validate(&self) -> Result<(), &'static str> {
        self.profile_update.validate()?;
        if !canonical_user_id(&self.profile.user_id) {
            return Err("invalid own user ID");
        }
        if self.profile.ext.as_ref().is_some_and(|ext| {
            METADATA_NAMESPACES.iter().any(|name| {
                ext.get(*name).and_then(serde_json::Value::as_object)
                    .is_some_and(|source| source.contains_key("profile_update"))
            })
        }) {
            return Err("final result cannot issue edit proof");
        }
        Ok(())
    }
}
// Recursively reject duplicate (including escaped-alias) members before Value,
// Profile.ext or an open DTO can collapse them. serde retains numeric wire kinds.
struct Unique(serde_json::Value);
impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = Unique;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("duplicate-free JSON")
            }
            fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<Unique, E> {
                serde_json::Number::from_f64(v)
                    .map(|v| Unique(v.into()))
                    .ok_or_else(|| E::custom("invalid JSON number"))
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_string<E: serde::de::Error>(self, v: String) -> Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Unique, E> {
                Ok(Unique(serde_json::Value::Null))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut a: A) -> Result<Unique, A::Error> {
                let mut out = Vec::new();
                while let Some(v) = a.next_element::<Unique>()? {
                    out.push(v.0);
                }
                Ok(Unique(out.into()))
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut a: A) -> Result<Unique, A::Error> {
                let mut out = serde_json::Map::new();
                while let Some((k, v)) = a.next_entry::<String, Unique>()? {
                    if out.insert(k, v.0).is_some() {
                        return Err(serde::de::Error::custom("duplicate member"));
                    }
                }
                Ok(Unique(out.into()))
            }
        }
        d.deserialize_any(V)
    }
}
fn bad(m: &'static str) -> serde_json::Error {
    <serde_json::Error as serde::de::Error>::custom(m)
}
fn unique(raw: &str, cap: usize) -> Result<serde_json::Value, serde_json::Error> {
    if raw.len() > cap {
        return Err(bad("profile JSON exceeds byte cap"));
    }
    serde_json::from_str::<Unique>(raw).map(|v| v.0)
}
fn decode<T: serde::de::DeserializeOwned>(raw: &str, cap: usize) -> Result<T, serde_json::Error> {
    serde_json::from_value(unique(raw, cap)?)
}
macro_rules! decoder {
    ($f:ident,$ty:ty) => {
        pub fn $f(raw: &str) -> Result<$ty, serde_json::Error> {
            decode(raw, MAX_BYTES)
        }
    };
}
decoder!(decode_fields, ProfileUpdateFields);
decoder!(decode_review, ProfileUpdateReview);
decoder!(decode_ack, ProfileUpdateAck);
decoder!(decode_read_params, ProfileUpdateReadParams);
decoder!(decode_profile_params, ProfileUpdateProfileParams);
decoder!(decode_metadata, ProfileUpdateMetadata);
decoder!(decode_capability, ProfileUpdateCapabilityParams);
decoder!(decode_profile_result, ProfileUpdateProfileResult);
pub fn decode_detail(raw: &str) -> Result<ProfileUpdateDetail, serde_json::Error> {
    decode(raw, MAX_ERROR_BYTES)
}
fn closed(v: &serde_json::Value, keys: &[&str]) -> bool {
    v.as_object()
        .is_some_and(|m| m.len() == keys.len() && keys.iter().all(|k| m.contains_key(*k)))
}
fn envelope(
    raw: &str,
    key: &str,
    cap: usize,
    body_cap: usize,
    method: Option<&str>,
) -> Result<serde_json::Value, serde_json::Error> {
    let v = unique(raw, cap)?;
    let shape = if method.is_some() {
        closed(&v, &["jsonrpc", "id", "method", key])
    } else {
        closed(&v, &["jsonrpc", "id", key])
    };
    if !shape
        || v["jsonrpc"] != "2.0"
        || !v["id"].as_i64().is_some_and(|n| n > 0)
        || method.is_some_and(|m| v["method"] != m)
    {
        return Err(bad("invalid original profile envelope"));
    }
    // Body budget counts original whitespace and escapes, not reconstructed JSON.
    let members: crate::group_create::RawMembers<'_> = serde_json::from_str(raw)?;
    let body = members
        .0
        .iter()
        .find(|(k, _)| k == key)
        .ok_or_else(|| bad("missing body"))?
        .1;
    if body.get().len() > body_cap {
        return Err(bad("profile body exceeds byte cap"));
    }
    Ok(v)
}
pub fn decode_profile_request(raw: &str) -> Result<serde_json::Value, serde_json::Error> {
    let v = envelope(
        raw,
        "params",
        MAX_FRAME_BYTES,
        MAX_BYTES,
        Some("profile.update"),
    )?;
    serde_json::from_value::<ProfileUpdateProfileParams>(v["params"].clone())?;
    Ok(v)
}
pub fn decode_read_request(raw: &str) -> Result<serde_json::Value, serde_json::Error> {
    let v = envelope(
        raw,
        "params",
        MAX_FRAME_BYTES,
        MAX_BYTES,
        Some("profile.get"),
    )?;
    serde_json::from_value::<ProfileUpdateReadParams>(v["params"].clone())?;
    Ok(v)
}
pub fn decode_profile_response(raw: &str) -> Result<serde_json::Value, serde_json::Error> {
    let v = envelope(raw, "result", MAX_FRAME_BYTES, MAX_BYTES, None)?;
    serde_json::from_value::<ProfileUpdateProfileResult>(v["result"].clone())?;
    Ok(v)
}
/// Detect present authority metadata across every original ancestor, including
/// duplicates. Missing authority does not close unrelated legacy result objects.
pub fn metadata_present(raw: &str) -> bool {
    fn walk(raw: &str, path: &[&str]) -> bool {
        let Ok(fields) = serde_json::from_str::<crate::group_create::RawMembers<'_>>(raw) else {
            return false;
        };
        fields
            .0
            .iter()
            .filter(|(k, _)| k == path[0])
            .any(|(_, v)| path.len() == 1 || walk(v.get(), &path[1..]))
    }
    METADATA_NAMESPACES.iter().any(|name| walk(raw, &["profile", "ext", name, "profile_update"]))
}
pub fn decode_read_result_metadata(
    raw: &str,
) -> Result<Option<ProfileUpdateMetadata>, serde_json::Error> {
    if !metadata_present(raw) {
        return Ok(None);
    }
    let v = unique(raw, MAX_BYTES)?;
    let mut declared = METADATA_NAMESPACES.iter()
        .filter_map(|name| v["profile"]["ext"].get(*name)?.get("profile_update"));
    let current = declared.next().ok_or_else(|| bad("missing original profile metadata"))?;
    if declared.next().is_some() {
        return Err(bad("ambiguous original profile metadata"));
    }
    let meta: ProfileUpdateMetadata = serde_json::from_value(current.clone())?;
    let profile: Profile = serde_json::from_value(v["profile"].clone())?;
    if meta.can_edit {
        let fields = meta.fields.as_ref().expect("validated fields");
        if !canonical_user_id(&profile.user_id) {
            return Err(bad("invalid original self ID"));
        }
        for (observed, expected) in [
            (&profile.first_name, &fields.first_name),
            (&profile.last_name, &fields.last_name),
            (&profile.bio, &fields.bio),
        ] {
            if observed.as_ref().is_some_and(|v| v != expected) {
                return Err(bad("ordinary profile contradicts complete edit fields"));
            }
        }
    }
    Ok(Some(meta))
}
pub fn decode_read_response_metadata(
    raw: &str,
    expected_read_id: i64,
) -> Result<Option<ProfileUpdateMetadata>, serde_json::Error> {
    let v = envelope(raw, "result", MAX_FRAME_BYTES, MAX_BYTES, None)?;
    if expected_read_id <= 0 || v["id"].as_i64() != Some(expected_read_id) {
        return Err(bad("wrong original read ID"));
    }
    let meta = decode_read_result_metadata(&v["result"].to_string())?;
    if meta
        .as_ref()
        .is_some_and(|m| m.can_edit && m.read_id != Some(expected_read_id))
    {
        return Err(bad("metadata tuple differs from original read"));
    }
    Ok(meta)
}
pub fn decode_matching_profile_response(
    raw: &str,
    final_id: i64,
    review: &ProfileUpdateReview,
    expected_user_id: &str,
) -> Result<serde_json::Value, serde_json::Error> {
    let v = decode_profile_response(raw)?;
    review.validate().map_err(bad)?;
    if final_id <= 0
        || v["id"].as_i64() != Some(final_id)
        || v["result"]["profile_update"]["proof_id"] != review.proof_id
        || v["result"]["profile_update"]["read_id"].as_i64() != Some(review.read_id)
        || !canonical_user_id(expected_user_id)
        || v["result"]["profile"]["user_id"] != expected_user_id
    {
        return Err(bad("original final tuple or self mismatch"));
    }
    Ok(v)
}
/// Inspect all original method/params members before collapse. This is a deny-only
/// admission selector, never proof that the original request is valid or owned.
pub fn profile_request_present(raw: &str) -> bool {
    let Ok(fields) = serde_json::from_str::<crate::group_create::RawMembers<'_>>(raw) else {
        return false;
    };
    fields.0.iter().any(|(k, v)| {
        k == "method"
            && serde_json::from_str::<String>(v.get()).is_ok_and(|m| m == "profile.update")
    }) && fields
        .0
        .iter()
        .filter(|(k, _)| k == "params")
        .any(|(_, v)| {
            serde_json::from_str::<crate::group_create::RawMembers<'_>>(v.get())
                .is_ok_and(|p| p.0.iter().any(|(k, _)| k == "review"))
        })
}
pub fn declarations_supported(
    initialize_api: &str,
    plugin_api: &str,
    caps: &Capabilities,
    methods: &[&str],
) -> bool {
    [initialize_api, plugin_api]
        .iter()
        .all(|s| crate::ApiVersion::parse(s).is_ok_and(|v| v.major == 1 && v.minor >= 12))
        && matches!(caps.get("profile"), Some(Flag::Bool(true)))
        && matches!(caps.get("profile.edit"),Some(Flag::Params(p)) if serde_json::from_value::<ProfileUpdateCapabilityParams>(serde_json::Value::Object(p.clone())).is_ok())
        && ["profile.get", "profile.update"]
            .iter()
            .all(|m| methods.contains(m))
}
/// Optional error detail syntax only; numeric/data.code matching and original
/// tuple comparison happen before any future runtime refusal interpretation.
pub fn decode_matching_refusal_response(
    raw: &str,
    final_id: i64,
    review: &ProfileUpdateReview,
) -> Result<serde_json::Value, serde_json::Error> {
    let v = envelope(raw, "error", MAX_ERROR_FRAME_BYTES, MAX_ERROR_BYTES, None)?;
    review.validate().map_err(bad)?;
    let e = &v["error"];
    let data = &e["data"];
    if v["id"].as_i64() != Some(final_id)
        || final_id <= 0
        || !closed(e, &["code", "message", "data"])
        || !e["message"].is_string()
        || !closed(data, &["code", "profile_update"])
    {
        return Err(bad("invalid strict profile error"));
    }
    let code: ErrorCode = serde_json::from_value(data["code"].clone())?;
    let d: ProfileUpdateDetail = serde_json::from_value(data["profile_update"].clone())?;
    if !code.is_known()
        || e["code"].as_i64() != Some(code.numeric())
        || d.proof_id != review.proof_id
        || d.read_id != review.read_id
        || (d.phase == "server_refused" && code != ErrorCode::InvalidParams)
    {
        return Err(bad("profile error tuple/code mismatch"));
    }
    Ok(v)
}

/// Validate a present additive ACK before the broad legacy result discards it.
pub fn validate_optional_result(raw: &str) -> Result<(), serde_json::Error> {
    let fields: crate::group_create::RawMembers<'_> = serde_json::from_str(raw)?;
    if fields.0.iter().any(|(k, _)| k == "profile_update") {
        let v = unique(raw, MAX_BYTES)?;
        let _: ProfileUpdateAck = serde_json::from_value(v["profile_update"].clone())?;
    }
    Ok(())
}
