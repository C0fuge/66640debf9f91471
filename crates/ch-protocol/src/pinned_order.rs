//! API1.14 original pinned order syntax and scalar correlation, never authority.
#![allow(missing_docs)]
use crate::{Capabilities, Flag};
use serde::{Deserialize, Serialize};
pub const MAX_BYTES: usize = 131_072;
pub const MAX_FRAME_BYTES: usize = MAX_BYTES + 4096;
pub const MAX_TEXT_BYTES: usize = 32768;
pub const MAX_ITEMS: usize = 64;
pub const KINDS: [&str; 6] = ["user", "bot", "savedMessages", "basicGroup", "supergroup", "broadcast"];
/// Syntax only; original native classification and full roster remain mandatory.
pub fn canonical_chat_id(v: &str) -> bool { crate::clear_history::canonical_chat_id(v) }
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
fn proof(v: &str) -> bool {
    v.len() == 64
        && v.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn account(v: &str) -> bool {
    !v.is_empty() && v.len() <= 256 && !v.contains('\0')
}
fn safe_label(v: &str) -> bool {
    !v.trim().is_empty()
        && v.len() <= MAX_TEXT_BYTES
        && !v.chars().any(|c| {
            c.is_control()
                || matches!(c,
        '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

contract!(PinnedOrderReview, ReviewWire { proof_id: String, read_id: i64 });
impl PinnedOrderReview {
    pub fn validate(&self) -> Result<(), &'static str> {
        if proof(&self.proof_id) && self.read_id > 0 { Ok(()) } else { Err("invalid original pinned order tuple") }
    }
}
contract!(PinnedOrderAck, AckWire { version: i64, proof_id: String, read_id: i64 });
impl PinnedOrderAck {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.version != 1 { return Err("unsupported pinned order version"); }
        PinnedOrderReview { proof_id: self.proof_id.clone(), read_id: self.read_id }.validate()
    }
}
contract!(PinnedOrderReadParams, ReadWire { account_id: String, folder_id: () });
impl PinnedOrderReadParams {
    pub fn validate(&self) -> Result<(), &'static str> {
        if account(&self.account_id) { Ok(()) } else { Err("invalid pinned order account") }
    }
}
fn order_valid(ids: &[String]) -> bool {
    (2..=MAX_ITEMS).contains(&ids.len()) && ids.iter().all(|id| canonical_chat_id(id))
        && ids.iter().collect::<std::collections::BTreeSet<_>>().len() == ids.len()
}
contract!(PinnedOrderProfileParams, ParamsWire { account_id: String, chat_ids: Vec<String>, folder_id: (), review: PinnedOrderReview });
impl PinnedOrderProfileParams {
    pub fn validate(&self) -> Result<(), &'static str> {
        self.review.validate()?;
        if account(&self.account_id) && order_valid(&self.chat_ids) { Ok(()) } else { Err("invalid reviewed pinned order") }
        // Changed, exact original roster permutation is checked by Native/Host ownership.
    }
}
contract!(PinnedItem, ItemWire { chat_id: String, label: String, kind: String });
impl PinnedItem {
    pub fn validate(&self) -> Result<(), &'static str> {
        if canonical_chat_id(&self.chat_id) && safe_label(&self.label) && KINDS.contains(&self.kind.as_str()) { Ok(()) }
        else { Err("invalid pinned item") }
    }
}
contract!(PinnedOrderPreviewResult, PreviewWire {
    version: i64, can_reorder: bool, items: Vec<PinnedItem>,
    #[serde(deserialize_with="nullable")] proof_id: Option<String>,
    #[serde(deserialize_with="nullable")] read_id: Option<i64>
});
impl PinnedOrderPreviewResult {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.version != 1 { return Err("unsupported pinned order version"); }
        if self.can_reorder {
            if !order_valid(&self.items.iter().map(|v|v.chat_id.clone()).collect::<Vec<_>>())
                || !self.proof_id.as_deref().is_some_and(proof) || !self.read_id.is_some_and(|id|id > 0) {
                return Err("missing complete original pinned roster");
            }
        } else if !self.items.is_empty() || self.proof_id.is_some() || self.read_id.is_some() {
            return Err("incoherent unavailable pinned roster");
        }
        for item in &self.items { item.validate()?; }
        let wire = PreviewWire { version:self.version, can_reorder:self.can_reorder, items:self.items.clone(), proof_id:self.proof_id.clone(), read_id:self.read_id };
        if serde_json::to_vec(&wire).map_err(|_|"invalid pinned roster")?.len() > MAX_BYTES { return Err("pinned roster exceeds byte cap"); }
        Ok(())
    }
}
contract!(PinnedOrderCapabilityParams, CapabilityWire { review_profile: i64, folder: String, force: bool });
impl PinnedOrderCapabilityParams {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.review_profile == 1 && self.folder == "inbox" && !self.force { Ok(()) } else { Err("unsupported pinned order declaration") }
    }
}
contract!(PinnedOrderProfileResult, ResultWire { pinned_order: PinnedOrderAck });
impl PinnedOrderProfileResult {
    pub fn validate(&self) -> Result<(), &'static str> { self.pinned_order.validate() }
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
        return Err(bad("pinned order JSON exceeds byte cap"));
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
        return Err(bad("invalid original pinned order envelope"));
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
        return Err(bad("pinned order body exceeds byte cap"));
    }
    Ok(v)
}


macro_rules! decoder {($f:ident,$ty:ty)=> {pub fn $f(raw:&str)->Result<$ty,serde_json::Error> {decode(raw,MAX_BYTES)}};}
decoder!(decode_item,PinnedItem);
decoder!(decode_review,PinnedOrderReview);
decoder!(decode_ack,PinnedOrderAck);
decoder!(decode_read_params,PinnedOrderReadParams);
decoder!(decode_profile_params,PinnedOrderProfileParams);
decoder!(decode_preview_result,PinnedOrderPreviewResult);
decoder!(decode_capability,PinnedOrderCapabilityParams);
decoder!(decode_profile_result,PinnedOrderProfileResult);
pub fn decode_profile_request(raw: &str) -> Result<serde_json::Value, serde_json::Error> {
    let v=envelope(raw,"params",MAX_FRAME_BYTES,MAX_BYTES,Some("chats.reorder_pinned"))?;
    serde_json::from_value::<PinnedOrderProfileParams>(v["params"].clone())?; Ok(v)
}
pub fn decode_read_request(raw: &str) -> Result<serde_json::Value, serde_json::Error> {
    let v=envelope(raw,"params",MAX_FRAME_BYTES,MAX_BYTES,Some("chats.preview_pinned_order"))?;
    serde_json::from_value::<PinnedOrderReadParams>(v["params"].clone())?; Ok(v)
}
pub fn decode_profile_response(raw: &str) -> Result<serde_json::Value, serde_json::Error> {
    let v=envelope(raw,"result",MAX_FRAME_BYTES,MAX_BYTES,None)?;
    serde_json::from_value::<PinnedOrderProfileResult>(v["result"].clone())?; Ok(v)
}
pub fn decode_matching_profile_response(raw: &str, final_id: i64, review: &PinnedOrderReview) -> Result<serde_json::Value,serde_json::Error> {
    let v=decode_profile_response(raw)?; review.validate().map_err(bad)?;
    if final_id<=0 || v["id"].as_i64()!=Some(final_id) || v["result"]["pinned_order"]["proof_id"]!=review.proof_id
        || v["result"]["pinned_order"]["read_id"].as_i64()!=Some(review.read_id) { return Err(bad("original pinned order final tuple mismatch")); } Ok(v)
}
pub fn decode_read_response(raw: &str, read_id: i64) -> Result<PinnedOrderPreviewResult,serde_json::Error> {
    let v=envelope(raw,"result",MAX_FRAME_BYTES,MAX_BYTES,None)?;
    let result:PinnedOrderPreviewResult=serde_json::from_value(v["result"].clone())?;
    if read_id<=0 || v["id"].as_i64()!=Some(read_id) || (result.can_reorder && result.read_id!=Some(read_id)) {
        return Err(bad("original pinned order read ID mismatch"));
    } Ok(result)
}
/// Optional ACK checked before broad Empty/DTO projection; original duplicates refuse.
pub fn validate_optional_result(raw: &str) -> Result<(),serde_json::Error> {
    let fields:crate::group_create::RawMembers<'_>=serde_json::from_str(raw)?;
    if fields.0.iter().any(|(k,_)|k=="pinned_order") {
        let v=unique(raw,MAX_BYTES)?;
        if !v["pinned_order"].is_null() { let _:PinnedOrderAck=serde_json::from_value(v["pinned_order"].clone())?; }
    } Ok(())
}
/// Deny-only selectors inspect all original ancestors; neither grants authority.
pub fn read_request_present(raw: &str) -> bool {
    serde_json::from_str::<crate::group_create::RawMembers<'_>>(raw).is_ok_and(|fields|
        fields.0.iter().any(|(k,v)|k=="method" && serde_json::from_str::<String>(v.get()).is_ok_and(|m|m=="chats.preview_pinned_order")))
}
pub fn profile_request_present(raw: &str) -> bool {
    let Ok(fields)=serde_json::from_str::<crate::group_create::RawMembers<'_>>(raw) else {return false;};
    fields.0.iter().any(|(k,v)|k=="method" && serde_json::from_str::<String>(v.get()).is_ok_and(|m|m=="chats.reorder_pinned"))
        && fields.0.iter().filter(|(k,_)|k=="params").any(|(_,v)|serde_json::from_str::<crate::group_create::RawMembers<'_>>(v.get()).is_ok_and(|p|p.0.iter().any(|(k,_)|k=="review")))
}
pub fn declarations_supported(initialize_api:&str, plugin_api:&str, caps:&Capabilities, methods:&[&str]) -> bool {
    [initialize_api,plugin_api].iter().all(|s|crate::ApiVersion::parse(s).is_ok_and(|v|v.major==1 && v.minor>=14))
        && matches!(caps.get("chat.reorder_pinned.preview"),Some(Flag::Bool(true)))
        && matches!(caps.get("chat.reorder_pinned"),Some(Flag::Params(p)) if serde_json::from_value::<PinnedOrderCapabilityParams>(serde_json::Value::Object(p.clone())).is_ok())
        && ["chats.preview_pinned_order","chats.reorder_pinned"].iter().all(|m|methods.contains(m))
}
