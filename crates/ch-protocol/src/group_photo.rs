//! API1.8 closed source/preview wire foundation. Pure validation only: no IO or permits.
//!
//! A valid body, path, descriptor or phase comparison never proves a live parent,
//! managed ownership, image decoding, SHA256 content equality or upload authority.
#![allow(missing_docs)]

use serde::{Deserialize, Serialize};

/// Maximum compressed source size.
pub const MAX_GROUP_PHOTO_BYTES: usize = 1_048_576;
/// Maximum encoded source result (including JSON syntax).
pub const MAX_GROUP_PHOTO_SOURCE_RESULT_BYTES: usize = 1_572_864;
/// Maximum encoded pure preview result.
pub const MAX_GROUP_PHOTO_PREVIEW_RESULT_BYTES: usize = 131_072;
/// Maximum canonical standard base64 size.
pub const MAX_GROUP_PHOTO_BASE64_BYTES: usize = 1_398_104;

// Each raw struct has a derived map visitor: duplicates, missing nullable fields and
// unknown fields are rejected before conversion. Public serialization validates too.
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

fn text(value: &str, max: usize) -> Result<(), &'static str> {
    if value.is_empty() || value.len() > max {
        Err("outside UTF-8 byte limit")
    } else {
        Ok(())
    }
}
fn hex(value: &str, len: usize) -> Result<(), &'static str> {
    if value.len() == len
        && value
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    {
        Ok(())
    } else {
        Err("expected exact lowercase hex")
    }
}
fn path(value: &str) -> Result<(), &'static str> {
    text(value, 4096)?;
    if value.contains('\0') {
        Err("NUL in path")
    } else {
        Ok(())
    }
}
fn bounded(value: i64, lo: i64, hi: i64) -> Result<(), &'static str> {
    if (lo..=hi).contains(&value) {
        Ok(())
    } else {
        Err("integer outside bounds")
    }
}

contract!(
    GroupPhotoSource,
    SourceWire {
        size: i64,
        sha256: String,
        format: String,
        width: i64,
        height: i64,
    }
);
impl GroupPhotoSource {
    pub fn validate(&self) -> Result<(), &'static str> {
        bounded(self.size, 1, MAX_GROUP_PHOTO_BYTES as i64)?;
        hex(&self.sha256, 64)?;
        bounded(self.width, 160, 1024)?;
        bounded(self.height, 160, 1024)?;
        if self.format != "png_rgb8_square_v1" || self.width != self.height {
            return Err("unsupported source format or non-square dimensions");
        }
        Ok(())
    }
}

contract!(
    GroupPreviewPhotoParams,
    PreviewParamsWire {
        account_id: String,
        chat_id: String,
        path: String,
    }
);
impl GroupPreviewPhotoParams {
    pub fn validate(&self) -> Result<(), &'static str> {
        text(&self.account_id, 256)?;
        text(&self.chat_id, 256)?;
        path(&self.path)
    }
}

contract!(
    GroupPreviewPhotoResult,
    PreviewResultWire {
        context: String,
        title: String,
        kind: String,
        current: String,
        operation: String,
        source: GroupPhotoSource,
    }
);
impl GroupPreviewPhotoResult {
    pub fn validate(&self) -> Result<(), &'static str> {
        hex(&self.context, 32)?;
        text(&self.title, 32768)?;
        if self.title.trim().is_empty() || self.title.chars().any(|c| c.is_control() || matches!(c,
            '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')) {
            return Err("unsafe or blank title");
        }
        self.source.validate()?;
        if self.kind != "supergroup"
            || !matches!(
                (self.current.as_str(), self.operation.as_str()),
                ("present", "replace") | ("absent", "set")
            )
        {
            return Err("incoherent kind/current/operation");
        }
        Ok(())
    }
}

contract!(
    SourcesGroupPhotoParams,
    SourceParamsWire {
        account_id: String,
        parent_request_id: i64,
    }
);
impl SourcesGroupPhotoParams {
    pub fn validate(&self) -> Result<(), &'static str> {
        text(&self.account_id, 256)?;
        bounded(self.parent_request_id, 1, i64::MAX)
    }
}

contract!(SourcesGroupPhotoResult, SourceResultWire {
    path: String, source: GroupPhotoSource,
    #[serde(deserialize_with = "nullable")]
    review_context: Option<String>,
    #[serde(deserialize_with = "nullable")]
    bytes_base64: Option<String>,
    remaining_ms: i64,
});
impl SourcesGroupPhotoResult {
    pub fn validate(&self) -> Result<(), &'static str> {
        path(&self.path)?;
        self.source.validate()?;
        bounded(self.remaining_ms, 1, 600000)?;
        match (&self.review_context, &self.bytes_base64) {
            (None, None) => Ok(()),
            (Some(context), Some(bytes)) => {
                hex(context, 32)?;
                if canonical_base64_size(bytes)? != self.source.size as usize {
                    return Err("base64 decoded size differs from source");
                }
                Ok(())
            }
            _ => Err("source nullable fields must have the same phase"),
        }
    }

    /// Compare to facts captured by the actual parent. This pure comparison grants no
    /// authority: the caller must separately prove connection, account, live Pending,
    /// private permit, original deadline/owner and one-use admission before any IO.
    pub fn validate_parent(
        &self,
        parent_method: &str,
        expected_path: &str,
        expected_source: &GroupPhotoSource,
        review_context: Option<&str>,
    ) -> Result<(), &'static str> {
        self.validate()?;
        expected_source.validate()?;
        if self.path != expected_path || &self.source != expected_source {
            return Err("source differs from original parent");
        }
        match parent_method {
            "group.preview_photo"
                if review_context.is_none()
                    && self.review_context.is_none()
                    && self.bytes_base64.is_none() =>
            {
                Ok(())
            }
            "group.edit_photo" => {
                let context = review_context.ok_or("missing captured context")?;
                hex(context, 32)?;
                if self.review_context.as_deref() != Some(context) || self.bytes_base64.is_none() {
                    return Err("final source must bind captured context and bytes");
                }
                Ok(())
            }
            _ => Err("unsupported parent method or source phase"),
        }
    }
}

// Check canonical padded base64 without allocating another source buffer. Checking
// zero pad bits distinguishes e.g. YQ== from the noncanonical YR==.
fn canonical_base64_size(value: &str) -> Result<usize, &'static str> {
    let bytes = value.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_GROUP_PHOTO_BASE64_BYTES || !bytes.len().is_multiple_of(4) {
        return Err("invalid base64 length");
    }
    fn digit(c: u8) -> Option<u8> {
        match c {
            b'A'..=b'Z' => Some(c - b'A'),
            b'a'..=b'z' => Some(c - b'a' + 26),
            b'0'..=b'9' => Some(c - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let padding = if bytes.ends_with(b"==") {
        2
    } else if bytes.ends_with(b"=") {
        1
    } else {
        0
    };
    if !bytes[..bytes.len() - padding]
        .iter()
        .all(|&c| digit(c).is_some())
    {
        return Err("invalid base64 alphabet");
    }
    if (padding == 2 && digit(bytes[bytes.len() - 3]).is_none_or(|n| n & 15 != 0))
        || (padding == 1 && digit(bytes[bytes.len() - 2]).is_none_or(|n| n & 3 != 0))
    {
        return Err("noncanonical base64 padding bits");
    }
    Ok(bytes.len() / 4 * 3 - padding)
}

/// Strict raw source result decoder: rejects duplicates and enforces the actual byte cap.
pub fn decode_source_result(raw: &str) -> Result<SourcesGroupPhotoResult, serde_json::Error> {
    if raw.len() > MAX_GROUP_PHOTO_SOURCE_RESULT_BYTES {
        return Err(<serde_json::Error as serde::de::Error>::custom(
            "source result exceeds byte cap",
        ));
    }
    serde_json::from_str(raw)
}
/// Strict raw preview decoder: rejects duplicates and enforces the actual byte cap.
pub fn decode_preview_result(raw: &str) -> Result<GroupPreviewPhotoResult, serde_json::Error> {
    if raw.len() > MAX_GROUP_PHOTO_PREVIEW_RESULT_BYTES {
        return Err(<serde_json::Error as serde::de::Error>::custom(
            "preview result exceeds byte cap",
        ));
    }
    serde_json::from_str(raw)
}

contract!(
    GroupPhotoUploadParams,
    UploadParamsWire {
        source: String,
        image: String,
        max_bytes: i64,
    }
);
impl GroupPhotoUploadParams {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.source == "host_bytes_v1"
            && self.image == "png_rgb8_square_v1"
            && self.max_bytes == 1048576
        {
            Ok(())
        } else {
            Err("unsupported group photo upload parameters")
        }
    }
}

contract!(
    GroupPhotoUploadDetail,
    UploadDetailWire {
        version: i64,
        phase: String,
        final_dispatched: bool,
        retry_safe: bool,
    }
);
impl GroupPhotoUploadDetail {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.version == 1
            && matches!(self.phase.as_str(), "before_remote" | "upload_only")
            && !self.final_dispatched
            && !self.retry_safe
        {
            Ok(())
        } else {
            Err("invalid group photo pre-final detail")
        }
    }
}
