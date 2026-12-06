//! API1.16 original current-session sign-out syntax; DTOs grant no cleanup authority.
#![allow(missing_docs)]
use crate::{Capabilities, Flag};
use serde::{Deserialize, Serialize};
pub const MAX_BYTES: usize = 131_072;
pub const MAX_FRAME_BYTES: usize = MAX_BYTES + 4096;
pub const MAX_TEXT_BYTES: usize = 4096;
pub const CLEANUP_KEYS: [&str; 3] = ["api_hash", "proxy_username", "proxy_password"];
macro_rules! contract {
    ($name:ident,$raw:ident {$($(#[$attr:meta])* $field:ident:$ty:ty),* $(,)?}) => {
        #[derive(Debug,Clone,PartialEq)] pub struct $name {$(pub $field:$ty),*}
        #[derive(Serialize,Deserialize)] #[serde(deny_unknown_fields)] struct $raw {$($(#[$attr])* $field:$ty),*}
        impl<'de> Deserialize<'de> for $name {fn deserialize<D:serde::Deserializer<'de>>(d:D)->Result<Self,D::Error> {
            let raw=$raw::deserialize(d)?;let v=Self {$($field:raw.$field),*};v.validate().map_err(serde::de::Error::custom)?;Ok(v)
        }}
        impl Serialize for $name {#[allow(clippy::clone_on_copy)] fn serialize<S:serde::Serializer>(&self,s:S)->Result<S::Ok,S::Error> {
            self.validate().map_err(serde::ser::Error::custom)?;$raw {$($field:self.$field.clone()),*}.serialize(s)
        }}
    };
}
fn nullable<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    Option::<T>::deserialize(d)
}
fn proof(v: &str) -> bool {
    v.len() == 64
        && v.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn account(v: &str) -> bool {
    !v.is_empty() && v.len() <= 256 && !v.contains('\0')
}
fn user(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 19
        && v.as_bytes()[0] != b'0'
        && v.bytes().all(|b| b.is_ascii_digit())
        && v.parse::<i64>().is_ok_and(|n| n > 0)
}
fn label(v: &str) -> bool {
    !v.trim().is_empty()&&v.len()<=MAX_TEXT_BYTES&&!v.chars().any(|c|c.is_control()||matches!(c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}
contract!(
    SignOutReview,
    ReviewWire {
        proof_id: String,
        read_id: i64
    }
);
impl SignOutReview {
    pub fn validate(&self) -> Result<(), &'static str> {
        if proof(&self.proof_id) && self.read_id > 0 {
            Ok(())
        } else {
            Err("invalid original sign-out tuple")
        }
    }
}
contract!(
    SignOutAck,
    AckWire {
        version: i64,
        proof_id: String,
        read_id: i64
    }
);
impl SignOutAck {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.version != 1 {
            return Err("unsupported sign-out version");
        }
        SignOutReview {
            proof_id: self.proof_id.clone(),
            read_id: self.read_id,
        }
        .validate()
    }
}
contract!(SignOutReadParams, ReadWire { account_id: String });
impl SignOutReadParams {
    pub fn validate(&self) -> Result<(), &'static str> {
        if account(&self.account_id) {
            Ok(())
        } else {
            Err("invalid sign-out account")
        }
    }
}
contract!(
    SignOutSelf,
    SelfWire {
        user_id: String,
        display_name: String
    }
);
impl SignOutSelf {
    pub fn validate(&self) -> Result<(), &'static str> {
        if user(&self.user_id) && label(&self.display_name) {
            Ok(())
        } else {
            Err("invalid sign-out self syntax")
        }
    }
}
contract!(
    SignOutProfileParams,
    ParamsWire {
        account_id: String,
        review: SignOutReview
    }
);
impl SignOutProfileParams {
    pub fn validate(&self) -> Result<(), &'static str> {
        self.review.validate()?;
        SignOutReadParams {
            account_id: self.account_id.clone(),
        }
        .validate()
    }
}
contract!(SignOutPreviewResult,PreviewWire {version:i64,can_sign_out:bool,
    #[serde(rename="self",deserialize_with="nullable")] self_user:Option<SignOutSelf>,
    #[serde(deserialize_with="nullable")] proof_id:Option<String>,
    #[serde(deserialize_with="nullable")] read_id:Option<i64>
});
impl SignOutPreviewResult {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.version != 1 {
            return Err("unsupported sign-out version");
        }
        if self.can_sign_out {
            self.self_user
                .as_ref()
                .ok_or("missing original self")?
                .validate()?;
            if !self.proof_id.as_deref().is_some_and(proof) || !self.read_id.is_some_and(|n| n > 0)
            {
                return Err("missing original sign-out tuple");
            }
        } else if self.self_user.is_some() || self.proof_id.is_some() || self.read_id.is_some() {
            return Err("incoherent unsupported sign-out");
        }
        Ok(())
    }
}
contract!(
    SignOutCapabilityParams,
    CapabilityWire {
        review_profile: i64,
        scope: String,
        local_suspend: String,
        future_auth_token: String
    }
);
impl SignOutCapabilityParams {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.review_profile == 1
            && self.scope == "current_authorization"
            && self.local_suspend == "disable_cleanup_on_ack"
            && self.future_auth_token == "discard"
        {
            Ok(())
        } else {
            Err("unsupported sign-out declaration")
        }
    }
}
contract!(
    SignOutProfileResult,
    ResultWire {
        sign_out: SignOutAck
    }
);
impl SignOutProfileResult {
    pub fn validate(&self) -> Result<(), &'static str> {
        self.sign_out.validate()
    }
}
contract!(
    SignOutCleanup,
    CleanupWire {
        proof_id: String,
        read_id: i64,
        final_id: i64
    }
);
impl SignOutCleanup {
    pub fn validate(&self) -> Result<(), &'static str> {
        SignOutReview {
            proof_id: self.proof_id.clone(),
            read_id: self.read_id,
        }
        .validate()?;
        if self.final_id > 0 {
            Ok(())
        } else {
            Err("invalid original final ID")
        }
    }
}
contract!(
    SignOutSecretsDeleteParams,
    DeleteWire {
        account_id: String,
        key: String,
        sign_out: SignOutCleanup
    }
);
impl SignOutSecretsDeleteParams {
    pub fn validate(&self) -> Result<(), &'static str> {
        self.sign_out.validate()?;
        if account(&self.account_id) && CLEANUP_KEYS.contains(&self.key.as_str()) {
            Ok(())
        } else {
            Err("invalid sign-out cleanup syntax")
        }
    }
}
// Recursively reject duplicate (including escaped-alias) members before Value,
// Conversation.ext or an open DTO can collapse them. serde retains numeric wire kinds.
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
        return Err(bad("sign-out JSON exceeds byte cap"));
    }
    serde_json::from_str::<Unique>(raw).map(|v| v.0)
}
fn decode<T: serde::de::DeserializeOwned>(raw: &str, cap: usize) -> Result<T, serde_json::Error> {
    serde_json::from_value(unique(raw, cap)?)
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
        return Err(bad("invalid original sign-out envelope"));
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
        return Err(bad("sign-out body exceeds byte cap"));
    }
    Ok(v)
}

macro_rules! decoder {
    ($f:ident,$ty:ty) => {
        pub fn $f(raw: &str) -> Result<$ty, serde_json::Error> {
            decode(raw, MAX_BYTES)
        }
    };
}
decoder!(decode_review, SignOutReview);
decoder!(decode_ack, SignOutAck);
decoder!(decode_read_params, SignOutReadParams);
decoder!(decode_self, SignOutSelf);
decoder!(decode_profile_params, SignOutProfileParams);
decoder!(decode_preview_result, SignOutPreviewResult);
decoder!(decode_capability, SignOutCapabilityParams);
decoder!(decode_profile_result, SignOutProfileResult);
decoder!(decode_cleanup, SignOutCleanup);
decoder!(decode_callback_params, SignOutSecretsDeleteParams);
pub fn decode_read_request(raw: &str) -> Result<serde_json::Value, serde_json::Error> {
    let v = envelope(
        raw,
        "params",
        MAX_FRAME_BYTES,
        MAX_BYTES,
        Some("account.preview_sign_out"),
    )?;
    serde_json::from_value::<SignOutReadParams>(v["params"].clone())?;
    Ok(v)
}
pub fn decode_profile_request(raw: &str) -> Result<serde_json::Value, serde_json::Error> {
    let v = envelope(
        raw,
        "params",
        MAX_FRAME_BYTES,
        MAX_BYTES,
        Some("account.sign_out"),
    )?;
    serde_json::from_value::<SignOutProfileParams>(v["params"].clone())?;
    Ok(v)
}
pub fn decode_profile_response(raw: &str) -> Result<serde_json::Value, serde_json::Error> {
    let v = envelope(raw, "result", MAX_FRAME_BYTES, MAX_BYTES, None)?;
    serde_json::from_value::<SignOutProfileResult>(v["result"].clone())?;
    Ok(v)
}
pub fn decode_matching_profile_response(
    raw: &str,
    final_id: i64,
    review: &SignOutReview,
) -> Result<serde_json::Value, serde_json::Error> {
    let v = decode_profile_response(raw)?;
    review.validate().map_err(bad)?;
    if final_id <= 0
        || v["id"].as_i64() != Some(final_id)
        || v["result"]["sign_out"]["proof_id"] != review.proof_id
        || v["result"]["sign_out"]["read_id"].as_i64() != Some(review.read_id)
    {
        return Err(bad("original sign-out final tuple mismatch"));
    }
    Ok(v)
}
pub fn decode_read_response(
    raw: &str,
    read_id: i64,
) -> Result<SignOutPreviewResult, serde_json::Error> {
    let v = envelope(raw, "result", MAX_FRAME_BYTES, MAX_BYTES, None)?;
    let result: SignOutPreviewResult = serde_json::from_value(v["result"].clone())?;
    if read_id <= 0
        || v["id"].as_i64() != Some(read_id)
        || (result.can_sign_out && result.read_id != Some(read_id))
    {
        return Err(bad("original sign-out read ID mismatch"));
    }
    Ok(result)
}
/// The callback's own ID keeps ordinary JSON-RPC integer/string semantics. Its
/// embedded original read/final IDs are positive integers and grant no deletion.
pub fn decode_callback_request(raw: &str) -> Result<serde_json::Value, serde_json::Error> {
    let v = unique(raw, MAX_FRAME_BYTES)?;
    if !closed(&v, &["jsonrpc", "id", "method", "params"])
        || v["jsonrpc"] != "2.0"
        || v["method"] != "secrets.delete"
    {
        return Err(bad("invalid sign-out cleanup envelope"));
    }
    let _: crate::RequestId = serde_json::from_value(v["id"].clone())?;
    let fields: crate::group_create::RawMembers<'_> = serde_json::from_str(raw)?;
    let body = fields
        .0
        .iter()
        .find(|(k, _)| k == "params")
        .ok_or_else(|| bad("missing cleanup params"))?
        .1;
    if body.get().len() > MAX_BYTES {
        return Err(bad("sign-out cleanup exceeds byte cap"));
    }
    serde_json::from_value::<SignOutSecretsDeleteParams>(v["params"].clone())?;
    Ok(v)
}
/// An absent/null optional ACK stays legacy; any declared non-null ACK is strict.
pub fn validate_optional_result(raw: &str) -> Result<(), serde_json::Error> {
    let fields: crate::group_create::RawMembers<'_> = serde_json::from_str(raw)?;
    if fields.0.iter().any(|(k, _)| k == "sign_out") {
        let v = unique(raw, MAX_BYTES)?;
        if !v["sign_out"].is_null() {
            let _: SignOutAck = serde_json::from_value(v["sign_out"].clone())?;
        }
    }
    Ok(())
}
/// A declared cleanup extension validates before open legacy params collapse.
pub fn validate_optional_callback_params(raw: &str) -> Result<(), serde_json::Error> {
    let fields: crate::group_create::RawMembers<'_> = serde_json::from_str(raw)?;
    if fields.0.iter().any(|(k, _)| k == "sign_out") {
        decode_callback_params(raw)?;
    }
    Ok(())
}
fn request_present(raw: &str, method: &str, nested: Option<&str>) -> bool {
    let Ok(fields) = serde_json::from_str::<crate::group_create::RawMembers<'_>>(raw) else {
        return false;
    };
    fields.0.iter().any(|(k, v)| {
        k == "method" && serde_json::from_str::<String>(v.get()).is_ok_and(|m| m == method)
    }) && nested.is_none_or(|key| {
        fields
            .0
            .iter()
            .filter(|(k, _)| k == "params")
            .any(|(_, v)| {
                serde_json::from_str::<crate::group_create::RawMembers<'_>>(v.get())
                    .is_ok_and(|p| p.0.iter().any(|(k, _)| k == key))
            })
    })
}
/// Deny-only selectors inspect every original ancestor before map collapse.
pub fn read_request_present(raw: &str) -> bool {
    request_present(raw, "account.preview_sign_out", None)
}
pub fn profile_request_present(raw: &str) -> bool {
    request_present(raw, "account.sign_out", Some("review"))
}
pub fn callback_request_present(raw: &str) -> bool {
    request_present(raw, "secrets.delete", Some("sign_out"))
}
/// Syntax support only; actual runtime still checks registered handlers and
/// the original pending final/account/key-generation cleanup grant.
pub fn cleanup_declarations_supported(
    initialize_api: &str,
    plugin_api: &str,
    caps: &Capabilities,
) -> bool {
    [initialize_api, plugin_api]
        .iter()
        .all(|s| crate::ApiVersion::parse(s).is_ok_and(|v| v.major == 1 && v.minor >= 16))
        && matches!(caps.get("sign_out.preview"), Some(Flag::Bool(true)))
        && matches!(caps.get("sign_out"),Some(Flag::Params(p)) if serde_json::from_value::<SignOutCapabilityParams>(serde_json::Value::Object(p.clone())).is_ok())
}
/// Deny-only presence check; no callback grant can arise from this value.
pub fn callback_params_present(raw: &str) -> bool {
    serde_json::from_str::<crate::group_create::RawMembers<'_>>(raw)
        .is_ok_and(|f| f.0.iter().any(|(k, _)| k == "sign_out"))
}
pub fn declarations_supported(
    initialize_api: &str,
    plugin_api: &str,
    caps: &Capabilities,
    methods: &[&str],
) -> bool {
    cleanup_declarations_supported(initialize_api, plugin_api, caps)
        && ["account.preview_sign_out", "account.sign_out"]
            .iter()
            .all(|m| methods.contains(m))
}
