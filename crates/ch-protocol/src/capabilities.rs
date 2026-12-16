//! Capabilities (spec §14): the map a plugin returns from `initialize`, the key registry and
//! the typed parameter objects.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize, de::DeserializeOwned};

#[path = "capabilities_gen.rs"]
mod generated;
pub use generated::*;
/// Exact reviewed own-profile declaration; a literal true grants no reviewed support.
pub use crate::profile_update::ProfileUpdateCapabilityParams;
pub use crate::chat_leave::ChatLeaveCapabilityParams;
pub use crate::pinned_order::PinnedOrderCapabilityParams;
pub use crate::folder_rules::FolderRulesCapabilityParams;
pub use crate::sign_out::SignOutCapabilityParams;

/// One capability value: `true`/`false`, or a parameter object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Flag {
    /// `true` = supported with defaults; `false` = not supported (same as absent).
    Bool(bool),
    /// Supported with these parameters.
    Params(serde_json::Map<String, serde_json::Value>),
}

impl Flag {
    /// Is the capability present?
    pub fn is_on(&self) -> bool {
        !matches!(self, Self::Bool(false))
    }
}

impl From<bool> for Flag {
    fn from(b: bool) -> Self {
        Self::Bool(b)
    }
}

/// The capability map. Keys outside [`CapabilityKey`] (vendor `x-<plugin-id>.<name>` keys,
/// or keys from a newer minor version) are kept and ignored.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Capabilities(pub BTreeMap<String, Flag>);

impl Capabilities {
    /// An empty map (only the required methods).
    pub fn new() -> Self {
        Self::default()
    }

    /// Declare `key` with default parameters.
    pub fn enable(&mut self, key: impl AsRef<str>) -> &mut Self {
        self.0.insert(key.as_ref().to_owned(), Flag::Bool(true));
        self
    }

    /// Declare `key` with a parameter object.
    pub fn enable_with<T: Serialize>(&mut self, key: impl AsRef<str>, params: &T) -> &mut Self {
        let v = serde_json::to_value(params).expect("capability params serialise");
        let flag = if matches!(key.as_ref(), "group.create.preview" | "group.join_by_link.preview" | "chat.reorder_pinned.preview" | "folders.rules.preview" | "sign_out.preview" | "send.schedule_album") {
            // These keys are literal-boolean only, including stored advertisements.
            Flag::Bool(matches!(v, serde_json::Value::Bool(true)))
        } else {
            match v {
                serde_json::Value::Object(m) => Flag::Params(m),
                serde_json::Value::Bool(b) => Flag::Bool(b),
                _ => Flag::Bool(true),
            }
        };
        self.0.insert(key.as_ref().to_owned(), flag);
        self
    }

    /// Is `key` declared (`true` or an object)?
    pub fn has(&self, key: impl AsRef<str>) -> bool {
        if matches!(key.as_ref(), "group.create.preview" | "group.join_by_link.preview" | "chat.reorder_pinned.preview" | "folders.rules.preview" | "sign_out.preview" | "send.schedule_album") {
            return matches!(self.get(key.as_ref()), Some(Flag::Bool(true)));
        }
        if key.as_ref() == "group.photo.upload" {
            return self.group_photo_upload_supported();
        }
        self.0.get(key.as_ref()).is_some_and(Flag::is_on)
    }

    /// The API 1.2 send-file source-lifetime promise, independently of upload support.
    /// This is never sufficient cleanup permission without that attempt's validated success
    /// and the core's own source/reference/lease checks. Unknown/malformed values grant none.
    pub fn file_source_released_on_success(&self) -> bool {
        match self.get("send.file") {
            Some(Flag::Params(params)) => {
                params.get("source_release").and_then(serde_json::Value::as_str)
                    == Some("on_success")
            }
            _ => false,
        }
    }

    /// Whether a supported MP4 attachment may be selected as video by the file picker.
    pub fn file_picker_mp4_video(&self) -> bool {
        matches!(self.get("send.file"), Some(Flag::Params(params))
            if params.get("mp4_video").and_then(serde_json::Value::as_bool) == Some(true))
    }

    /// Only the exact closed API1.8 object grants this subset. This is support,
    /// never a source permit, parent correlation or upload authority.
    pub fn group_photo_upload_supported(&self) -> bool {
        match self.get("group.photo.upload") {
            Some(Flag::Params(params)) => serde_json::from_value::<GroupPhotoUploadParams>(
                serde_json::Value::Object(params.clone())).is_ok(),
            _ => false,
        }
    }

    /// The raw flag.
    pub fn get(&self, key: impl AsRef<str>) -> Option<&Flag> {
        self.0.get(key.as_ref())
    }

    /// Full offline reporting requires the original flag without a presence limit.
    pub fn ghost_reports_offline(&self) -> bool {
        match self.get("ghost_mode") {
            Some(Flag::Bool(true)) => true,
            Some(Flag::Params(params)) => params.is_empty(),
            _ => false,
        }
    }

    /// The typed parameters of `key`. `None` when the key is absent or `false`; `true`
    /// yields `T::default()` (every parameter has a default, §14.1).
    pub fn params<T: DeserializeOwned + Default>(
        &self,
        key: impl AsRef<str>,
    ) -> Option<Result<T, serde_json::Error>> {
        match self.0.get(key.as_ref())? {
            Flag::Bool(false) => None,
            Flag::Bool(true) => Some(Ok(T::default())),
            Flag::Params(m) => Some(serde_json::from_value(serde_json::Value::Object(m.clone()))),
        }
    }

    /// Keys this version does not know and that are not vendor keys.
    pub fn unknown_keys(&self) -> impl Iterator<Item = &str> {
        self.0
            .keys()
            .map(String::as_str)
            .filter(|k| !k.starts_with("x-") && !CapabilityKey::from(*k).is_known())
    }
}

impl<K: Into<String>> FromIterator<(K, Flag)> for Capabilities {
    fn from_iter<I: IntoIterator<Item = (K, Flag)>>(iter: I) -> Self {
        Self(iter.into_iter().map(|(k, v)| (k.into(), v)).collect())
    }
}
