//! API1.15 original folder rules syntax and scalar correlation, never authority.
#![allow(missing_docs)]
use crate::{Capabilities, Flag};
use serde::{Deserialize, Serialize};
pub const MAX_BYTES: usize = 131_072;
pub const MAX_FRAME_BYTES: usize = MAX_BYTES + 4096;
pub const MAX_TEXT_BYTES: usize = 4096;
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

/// Supported original ordinary-folder selector syntax; never target authority.
pub fn canonical_folder_id(v: &str) -> bool {
    !v.is_empty() && v.len() <= 10 && v.as_bytes()[0] != b'0'
        && v.bytes().all(|b|b.is_ascii_digit()) && v.parse::<i32>().is_ok_and(|n|n>=2)
}
pub const KINDS: [&str;5] = ["contacts","non_contacts","groups","channels","bots"];
pub const FIELDS: [&str;4] = ["include_kinds","exclude_muted","exclude_read","exclude_archived"];
fn kinds(v:&[String])->bool {
    v.len()<=KINDS.len() && v.iter().all(|s|KINDS.contains(&s.as_str()))
        && v.windows(2).all(|p|KINDS.iter().position(|k|*k==p[0]).unwrap() < KINDS.iter().position(|k|*k==p[1]).unwrap())
}
// Optional changed fields may be absent, never explicitly null; do not insert defaults.
fn present<'de,D:serde::Deserializer<'de>,T:Deserialize<'de>>(d:D)->Result<Option<T>,D::Error> {
    T::deserialize(d).map(Some)
}
contract!(FolderRulesReview,ReviewWire {proof_id:String,read_id:i64});
impl FolderRulesReview {
    pub fn validate(&self)->Result<(),&'static str> {
        if proof(&self.proof_id) && self.read_id>0 {Ok(())} else {Err("invalid original folder rules tuple")}
    }
}
contract!(FolderRulesAck,AckWire {version:i64,proof_id:String,read_id:i64});
impl FolderRulesAck {
    pub fn validate(&self)->Result<(),&'static str> {
        if self.version!=1 {return Err("unsupported folder rules version");}
        FolderRulesReview {proof_id:self.proof_id.clone(),read_id:self.read_id}.validate()
    }
}
contract!(FolderRulesReadParams,ReadWire {account_id:String,folder_id:String});
impl FolderRulesReadParams {
    pub fn validate(&self)->Result<(),&'static str> {
        if account(&self.account_id) && canonical_folder_id(&self.folder_id) {Ok(())} else {Err("invalid folder rules selector")}
    }
}
contract!(ReferenceCounts,CountsWire {included:i64,pinned:i64,excluded:i64});
impl ReferenceCounts {
    pub fn validate(&self)->Result<(),&'static str> {
        if [self.included,self.pinned,self.excluded].iter().all(|n|(0..=4096).contains(n)) {Ok(())} else {Err("invalid original reference counts")}
    }
}
contract!(EditableRules,RulesWire {include_kinds:Vec<String>,exclude_muted:bool,exclude_read:bool,exclude_archived:bool});
impl EditableRules {
    pub fn validate(&self)->Result<(),&'static str> {
        if kinds(&self.include_kinds) {Ok(())} else {Err("invalid canonical folder categories")}
    }
    /// A local expression guard from read-only original counts, not dynamic membership.
    pub fn supported_expression(&self,counts:&ReferenceCounts)->bool {
        self.validate().is_ok() && counts.validate().is_ok()
            && (!self.include_kinds.is_empty() || counts.included+counts.pinned>0)
            && !(self.include_kinds.len()==5 && !self.exclude_muted && !self.exclude_read && self.exclude_archived
                && counts.included==0 && counts.pinned==0 && counts.excluded==0)
    }
}
contract!(EditableFolder,FolderWire {folder_id:String,title:String,rules:EditableRules,reference_counts:ReferenceCounts});
impl EditableFolder {
    pub fn validate(&self)->Result<(),&'static str> {
        self.rules.validate()?;self.reference_counts.validate()?;
        if canonical_folder_id(&self.folder_id) && safe_label(&self.title) && self.rules.supported_expression(&self.reference_counts) {Ok(())}
        else {Err("invalid supported editable folder syntax")}
    }
}
contract!(RuleChanges,ChangesWire {
    #[serde(default,skip_serializing_if="Option::is_none",deserialize_with="present")] include_kinds:Option<Vec<String>>,
    #[serde(default,skip_serializing_if="Option::is_none",deserialize_with="present")] exclude_muted:Option<bool>,
    #[serde(default,skip_serializing_if="Option::is_none",deserialize_with="present")] exclude_read:Option<bool>,
    #[serde(default,skip_serializing_if="Option::is_none",deserialize_with="present")] exclude_archived:Option<bool>
});
impl RuleChanges {
    pub fn validate(&self)->Result<(),&'static str> {
        if self.include_kinds.is_none() && self.exclude_muted.is_none() && self.exclude_read.is_none() && self.exclude_archived.is_none() {return Err("empty folder rule changes");}
        if self.include_kinds.as_ref().is_some_and(|v|!kinds(v)) {return Err("invalid changed canonical categories");}
        // Every supplied value must differ from the original: Native/Host compare the sealed original.
        Ok(())
    }
}
contract!(FolderRulesProfileParams,ParamsWire {account_id:String,folder_id:String,rules:RuleChanges,review:FolderRulesReview});
impl FolderRulesProfileParams {
    pub fn validate(&self)->Result<(),&'static str> {
        self.rules.validate()?;self.review.validate()?;
        FolderRulesReadParams {account_id:self.account_id.clone(),folder_id:self.folder_id.clone()}.validate()
    }
}
contract!(FolderRulesPreviewResult,PreviewWire {
    version:i64,can_edit:bool,
    #[serde(deserialize_with="nullable")] folder:Option<EditableFolder>,
    #[serde(deserialize_with="nullable")] proof_id:Option<String>,
    #[serde(deserialize_with="nullable")] read_id:Option<i64>
});
impl FolderRulesPreviewResult {
    pub fn validate(&self)->Result<(),&'static str> {
        if self.version!=1 {return Err("unsupported folder rules version");}
        if self.can_edit {
            let folder=self.folder.as_ref().ok_or("missing original editable folder")?;folder.validate()?;
            if !self.proof_id.as_deref().is_some_and(proof) || !self.read_id.is_some_and(|n|n>0) {return Err("missing original folder rules tuple");}
        } else if self.folder.is_some() || self.proof_id.is_some() || self.read_id.is_some() {return Err("incoherent unsupported folder rules preview");}
        let wire=PreviewWire {version:self.version,can_edit:self.can_edit,folder:self.folder.clone(),proof_id:self.proof_id.clone(),read_id:self.read_id};
        if serde_json::to_vec(&wire).map_err(|_|"invalid folder rules result")?.len()>MAX_BYTES {return Err("folder rules preview exceeds byte cap");}
        Ok(())
    }
}
contract!(FolderRulesCapabilityParams,CapabilityWire {review_profile:i64,fields:Vec<String>});
impl FolderRulesCapabilityParams {
    pub fn validate(&self)->Result<(),&'static str> {
        if self.review_profile==1 && self.fields.iter().map(String::as_str).eq(FIELDS) {Ok(())} else {Err("unsupported folder rules declaration")}
    }
}
contract!(FolderRulesProfileResult,ResultWire {folder_rules:FolderRulesAck});
impl FolderRulesProfileResult {pub fn validate(&self)->Result<(),&'static str> {self.folder_rules.validate()}}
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
        return Err(bad("folder rules JSON exceeds byte cap"));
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
        return Err(bad("invalid original folder rules envelope"));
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
        return Err(bad("folder rules body exceeds byte cap"));
    }
    Ok(v)
}


macro_rules! decoder {($f:ident,$ty:ty)=> {pub fn $f(raw:&str)->Result<$ty,serde_json::Error> {decode(raw,MAX_BYTES)}};}
decoder!(decode_editable_folder,EditableFolder);
decoder!(decode_editable_rules,EditableRules);
decoder!(decode_reference_counts,ReferenceCounts);
decoder!(decode_rule_changes,RuleChanges);
decoder!(decode_review,FolderRulesReview);
decoder!(decode_ack,FolderRulesAck);
decoder!(decode_read_params,FolderRulesReadParams);
decoder!(decode_profile_params,FolderRulesProfileParams);
decoder!(decode_preview_result,FolderRulesPreviewResult);
decoder!(decode_capability,FolderRulesCapabilityParams);
decoder!(decode_profile_result,FolderRulesProfileResult);
pub fn decode_profile_request(raw: &str) -> Result<serde_json::Value, serde_json::Error> {
    let v=envelope(raw,"params",MAX_FRAME_BYTES,MAX_BYTES,Some("folders.set_rules"))?;
    serde_json::from_value::<FolderRulesProfileParams>(v["params"].clone())?; Ok(v)
}
pub fn decode_read_request(raw: &str) -> Result<serde_json::Value, serde_json::Error> {
    let v=envelope(raw,"params",MAX_FRAME_BYTES,MAX_BYTES,Some("folders.preview_rules"))?;
    serde_json::from_value::<FolderRulesReadParams>(v["params"].clone())?; Ok(v)
}
pub fn decode_profile_response(raw: &str) -> Result<serde_json::Value, serde_json::Error> {
    let v=envelope(raw,"result",MAX_FRAME_BYTES,MAX_BYTES,None)?;
    serde_json::from_value::<FolderRulesProfileResult>(v["result"].clone())?; Ok(v)
}
pub fn decode_matching_profile_response(raw: &str, final_id: i64, review: &FolderRulesReview) -> Result<serde_json::Value,serde_json::Error> {
    let v=decode_profile_response(raw)?; review.validate().map_err(bad)?;
    if final_id<=0 || v["id"].as_i64()!=Some(final_id) || v["result"]["folder_rules"]["proof_id"]!=review.proof_id
        || v["result"]["folder_rules"]["read_id"].as_i64()!=Some(review.read_id) { return Err(bad("original folder rules final tuple mismatch")); } Ok(v)
}
pub fn decode_read_response(raw: &str, read_id: i64) -> Result<FolderRulesPreviewResult,serde_json::Error> {
    let v=envelope(raw,"result",MAX_FRAME_BYTES,MAX_BYTES,None)?;
    let result:FolderRulesPreviewResult=serde_json::from_value(v["result"].clone())?;
    if read_id<=0 || v["id"].as_i64()!=Some(read_id) || (result.can_edit && result.read_id!=Some(read_id)) {
        return Err(bad("original folder rules read ID mismatch"));
    } Ok(result)
}
/// Optional ACK checked before broad Empty/DTO projection; original duplicates refuse.
pub fn validate_optional_result(raw: &str) -> Result<(),serde_json::Error> {
    let fields:crate::group_create::RawMembers<'_>=serde_json::from_str(raw)?;
    if fields.0.iter().any(|(k,_)|k=="folder_rules") {
        let v=unique(raw,MAX_BYTES)?;
        if !v["folder_rules"].is_null() { let _:FolderRulesAck=serde_json::from_value(v["folder_rules"].clone())?; }
    } Ok(())
}
/// Deny-only selectors inspect all original ancestors; neither grants authority.
pub fn read_request_present(raw: &str) -> bool {
    serde_json::from_str::<crate::group_create::RawMembers<'_>>(raw).is_ok_and(|fields|
        fields.0.iter().any(|(k,v)|k=="method" && serde_json::from_str::<String>(v.get()).is_ok_and(|m|m=="folders.preview_rules")))
}
pub fn profile_request_present(raw: &str) -> bool {
    let Ok(fields)=serde_json::from_str::<crate::group_create::RawMembers<'_>>(raw) else {return false;};
    fields.0.iter().any(|(k,v)|k=="method" && serde_json::from_str::<String>(v.get()).is_ok_and(|m|m=="folders.set_rules"))
        && fields.0.iter().filter(|(k,_)|k=="params").any(|(_,v)|serde_json::from_str::<crate::group_create::RawMembers<'_>>(v.get()).is_ok_and(|p|p.0.iter().any(|(k,_)|k=="review")))
}
pub fn declarations_supported(initialize_api:&str, plugin_api:&str, caps:&Capabilities, methods:&[&str]) -> bool {
    [initialize_api,plugin_api].iter().all(|s|crate::ApiVersion::parse(s).is_ok_and(|v|v.major==1 && v.minor>=15))
        && caps.has("folders") && caps.has("folders.matching")
        && matches!(caps.get("folders.rules.preview"),Some(Flag::Bool(true)))
        && matches!(caps.get("folders.rules"),Some(Flag::Params(p)) if serde_json::from_value::<FolderRulesCapabilityParams>(serde_json::Value::Object(p.clone())).is_ok())
        && ["folders.preview_rules","folders.set_rules"].iter().all(|m|methods.contains(m))
}
