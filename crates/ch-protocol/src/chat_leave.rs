//! API1.13 reviewed original chat leave syntax, never runtime authority.
#![allow(missing_docs)]
use crate::{Capabilities, Flag, dto::Conversation};
use serde::{Deserialize, Serialize};
pub const MAX_BYTES:usize=131_072;
pub const MAX_FRAME_BYTES:usize=MAX_BYTES+4096;
pub const MAX_TEXT_BYTES:usize=32768;
pub const KINDS:[&str;3]=["basicGroup","supergroup","broadcast"];
pub const MAX_KINDS:[&str;2]=["basicGroup","broadcast"];
/// Marked group/channel syntax only; actual peer classification remains native.
pub fn canonical_chat_id(v:&str)->bool {
    v.starts_with('-') && crate::clear_history::canonical_chat_id(v)
}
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
contract!(ChatLeaveReview, ReviewWire {proof_id:String,read_id:i64});
impl ChatLeaveReview {
    pub fn validate(&self)->Result<(), &'static str> {
        if proof(&self.proof_id) && self.read_id>0 {Ok(())} else {Err("invalid original leave tuple")}
    }
}
contract!(ChatLeaveAck,AckWire {version:i64,proof_id:String,read_id:i64});
impl ChatLeaveAck {
    pub fn validate(&self)->Result<(), &'static str> {
        if self.version!=1 {return Err("unsupported leave version");}
        ChatLeaveReview {proof_id:self.proof_id.clone(),read_id:self.read_id}.validate()
    }
}
contract!(ChatLeaveReadParams,ReadParamsWire {account_id:String,chat_id:String});
impl ChatLeaveReadParams {
    pub fn validate(&self)->Result<(), &'static str> {
        if account(&self.account_id) && canonical_chat_id(&self.chat_id) {Ok(())} else {Err("invalid original leave target")}
    }
}
contract!(ChatLeaveProfileParams,ParamsWire {account_id:String,chat_id:String,delete:bool,review:ChatLeaveReview});
impl ChatLeaveProfileParams {
    pub fn validate(&self)->Result<(), &'static str> {
        self.review.validate()?;
        if self.delete {return Err("reviewed leave never deletes history");}
        ChatLeaveReadParams {account_id:self.account_id.clone(),chat_id:self.chat_id.clone()}.validate()
    }
}
contract!(ChatLeaveMetadata,MetadataWire {
    version:i64,can_leave:bool,
    #[serde(deserialize_with="nullable")] kind:Option<String>,
    #[serde(deserialize_with="nullable")] peer_label:Option<String>,
    #[serde(deserialize_with="nullable")] proof_id:Option<String>,
    #[serde(deserialize_with="nullable")] read_id:Option<i64>
});
impl ChatLeaveMetadata {
    pub fn validate(&self)->Result<(), &'static str> {
        if self.version!=1 {return Err("unsupported leave version");}
        if self.can_leave {
            if self.kind.as_deref().is_some_and(|s| KINDS.contains(&s))
                && self.peer_label.as_deref().is_some_and(safe_label)
                && self.proof_id.as_deref().is_some_and(proof)
                && self.read_id.is_some_and(|v|v>0) {Ok(())} else {Err("missing original leave observation")}
        } else if self.kind.is_none() && self.peer_label.is_none() && self.proof_id.is_none() && self.read_id.is_none() {Ok(())}
        else {Err("incoherent unavailable leave metadata")}
    }
}
contract!(ChatLeaveCapabilityParams,CapabilityWire {review_profile:i64,delete:bool,kinds:Vec<String>});
impl ChatLeaveCapabilityParams {
    pub fn validate(&self)->Result<(), &'static str> {
        if !self.delete && match self.review_profile {
            1 => self.kinds==KINDS,
            2 => self.kinds==MAX_KINDS,
            _ => false,
        } {Ok(())} else {Err("unsupported leave declaration")}
    }
}
contract!(ChatLeaveProfileResult,ResultWire {chat_leave:ChatLeaveAck});
impl ChatLeaveProfileResult {
    pub fn validate(&self)->Result<(), &'static str> {self.chat_leave.validate()}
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
        return Err(bad("leave JSON exceeds byte cap"));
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
        return Err(bad("invalid original leave envelope"));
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
        return Err(bad("leave body exceeds byte cap"));
    }
    Ok(v)
}

macro_rules! decoder {($f:ident,$ty:ty)=> {pub fn $f(raw:&str)->Result<$ty,serde_json::Error> {decode(raw,MAX_BYTES)}};}
decoder!(decode_review,ChatLeaveReview);
decoder!(decode_ack,ChatLeaveAck);
decoder!(decode_read_params,ChatLeaveReadParams);
decoder!(decode_profile_params,ChatLeaveProfileParams);
decoder!(decode_metadata,ChatLeaveMetadata);
decoder!(decode_capability,ChatLeaveCapabilityParams);
decoder!(decode_profile_result,ChatLeaveProfileResult);
pub fn decode_profile_request(raw:&str)->Result<serde_json::Value,serde_json::Error> {
    let v=envelope(raw,"params",MAX_FRAME_BYTES,MAX_BYTES,Some("chats.leave"))?;
    serde_json::from_value::<ChatLeaveProfileParams>(v["params"].clone())?;Ok(v)
}
pub fn decode_read_request(raw:&str)->Result<serde_json::Value,serde_json::Error> {
    let v=envelope(raw,"params",MAX_FRAME_BYTES,MAX_BYTES,Some("chats.get"))?;
    serde_json::from_value::<ChatLeaveReadParams>(v["params"].clone())?;Ok(v)
}
pub fn decode_profile_response(raw:&str)->Result<serde_json::Value,serde_json::Error> {
    let v=envelope(raw,"result",MAX_FRAME_BYTES,MAX_BYTES,None)?;
    serde_json::from_value::<ChatLeaveProfileResult>(v["result"].clone())?;Ok(v)
}
/// Deny-only presence scan traverses every original ancestor before map collapse.
pub fn metadata_present(raw:&str)->bool {
    metadata_namespace_present(raw,"telegram") || metadata_namespace_present(raw,"max")
}
fn metadata_namespace_present(raw:&str,namespace:&str)->bool {
    fn walk(raw:&str,path:&[&str])->bool {
        let Ok(fields)=serde_json::from_str::<crate::group_create::RawMembers<'_>>(raw) else {return false;};
        fields.0.iter().filter(|(k,_)|k==path[0]).any(|(_,v)|path.len()==1||walk(v.get(),&path[1..]))
    }
    walk(raw,&["conversation","ext",namespace,"chat_leave"])
}
pub fn decode_read_result_metadata(raw:&str)->Result<Option<ChatLeaveMetadata>,serde_json::Error> {
    let namespace=match (metadata_namespace_present(raw,"telegram"),metadata_namespace_present(raw,"max")) {
        (false,false)=>return Ok(None),
        (true,false)=>"telegram",
        (false,true)=>"max",
        (true,true)=>return Err(bad("ambiguous leave metadata namespace")),
    };
    let v=unique(raw,MAX_BYTES)?;
    let mut current=&v;
    for key in ["conversation","ext",namespace,"chat_leave"] {
        current=current.as_object().and_then(|v|v.get(key)).ok_or_else(||bad("invalid leave metadata ancestor"))?;
    }
    let meta:ChatLeaveMetadata=serde_json::from_value(current.clone())?;
    let conversation:Conversation=serde_json::from_value(v["conversation"].clone())?;
    if meta.can_leave && (!canonical_chat_id(&conversation.id)
        || (namespace=="max" && !meta.kind.as_deref().is_some_and(|kind|MAX_KINDS.contains(&kind)))
        || conversation.title.as_deref()!=meta.peer_label.as_deref()
        || (meta.kind.as_deref()==Some("broadcast") && conversation.kind!=crate::dto::ConversationKind::Channel)
        || (meta.kind.as_deref()!=Some("broadcast") && conversation.kind!=crate::dto::ConversationKind::Group)) {return Err(bad("leave observation contradicts conversation"));}
    Ok(Some(meta))
}
pub fn decode_read_response_metadata(raw:&str,expected_read_id:i64)->Result<Option<ChatLeaveMetadata>,serde_json::Error> {
    decode_read_response_metadata_for(raw,expected_read_id,"telegram")
}
pub fn decode_read_response_metadata_for(raw:&str,expected_read_id:i64,plugin:&str)->Result<Option<ChatLeaveMetadata>,serde_json::Error> {
    let v=envelope(raw,"result",MAX_FRAME_BYTES,MAX_BYTES,None)?;
    if expected_read_id<=0||v["id"].as_i64()!=Some(expected_read_id) {return Err(bad("wrong original leave read ID"));}
    let result=v["result"].to_string();
    let unexpected=if plugin=="max" {"telegram"} else {"max"};
    if metadata_namespace_present(&result,unexpected) {return Err(bad("foreign leave metadata namespace"));}
    let meta=decode_read_result_metadata(&result)?;
    if meta.as_ref().is_some_and(|m|m.can_leave&&m.read_id!=Some(expected_read_id)) {return Err(bad("leave metadata tuple mismatch"));}Ok(meta)
}
pub fn decode_matching_profile_response(raw:&str,final_id:i64,review:&ChatLeaveReview)->Result<serde_json::Value,serde_json::Error> {
    let v=decode_profile_response(raw)?;review.validate().map_err(bad)?;
    if final_id<=0||v["id"].as_i64()!=Some(final_id)||v["result"]["chat_leave"]["proof_id"]!=review.proof_id
        ||v["result"]["chat_leave"]["read_id"].as_i64()!=Some(review.read_id) {return Err(bad("original leave final tuple mismatch"));}Ok(v)
}
/// Optional additive ACK is checked before legacy Empty discards extension data.
pub fn validate_optional_result(raw:&str)->Result<(),serde_json::Error> {
    let fields:crate::group_create::RawMembers<'_>=serde_json::from_str(raw)?;
    if fields.0.iter().any(|(k,_)|k=="chat_leave") {
        // Inspect original members before accepting the broad nullable field:
        // duplicate/escaped aliases are invalid even when both values are null.
        let v=unique(raw,MAX_BYTES)?;
        if !v["chat_leave"].is_null() {
            let _:ChatLeaveAck=serde_json::from_value(v["chat_leave"].clone())?;
        }
    }
    Ok(())
}
/// Deny-only selector; it never grants ownership or establishes valid syntax.
pub fn profile_request_present(raw:&str)->bool {
    let Ok(fields)=serde_json::from_str::<crate::group_create::RawMembers<'_>>(raw) else {return false;};
    fields.0.iter().any(|(k,v)|k=="method"&&serde_json::from_str::<String>(v.get()).is_ok_and(|m|m=="chats.leave"))
        && fields.0.iter().filter(|(k,_)|k=="params").any(|(_,v)|serde_json::from_str::<crate::group_create::RawMembers<'_>>(v.get()).is_ok_and(|p|p.0.iter().any(|(k,_)|k=="review")))
}
pub fn declarations_supported(initialize_api:&str,plugin_api:&str,caps:&Capabilities,methods:&[&str])->bool {
    declarations_supported_for(initialize_api,plugin_api,caps,methods,"telegram")
}
pub fn declarations_supported_for(initialize_api:&str,plugin_api:&str,caps:&Capabilities,methods:&[&str],plugin:&str)->bool {
    let (version,profile)=if plugin=="max" {(17,2)} else {(13,1)};
    [initialize_api,plugin_api].iter().all(|s|crate::ApiVersion::parse(s).is_ok_and(|v|v.major==1&&v.minor>=version))
        && matches!(caps.get("chat.get"),Some(Flag::Bool(true)))
        && matches!(caps.get("chat.leave"),Some(Flag::Params(p)) if serde_json::from_value::<ChatLeaveCapabilityParams>(serde_json::Value::Object(p.clone())).is_ok_and(|v|v.review_profile==profile))
        && ["chats.get","chats.leave"].iter().all(|m|methods.contains(m))
}
