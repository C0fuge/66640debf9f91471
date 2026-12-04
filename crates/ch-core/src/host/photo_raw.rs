//! Original JSON spans only. No path, owner, phase or request authority.
use crate::host::transport::Frame;
use ch_protocol::{ErrorObject, group_photo, jsonrpc::RequestId};
use serde::Deserialize;

// Validate syntax without Value's duplicate-collapsing map, then identify the
// original top-level value spans. Nested strings/escapes are handled as bytes;
// syntax validation has already ruled out unbalanced or invalid JSON.
pub(super) fn members(raw: &[u8]) -> Option<Vec<(String, &[u8])>> {
    let mut de = serde_json::Deserializer::from_slice(raw);
    serde::de::IgnoredAny::deserialize(&mut de).ok()?;
    de.end().ok()?;
    fn ws(raw: &[u8], i: &mut usize) {
        while raw.get(*i).is_some_and(u8::is_ascii_whitespace) {
            *i += 1;
        }
    }
    fn end(raw: &[u8], mut i: usize) -> usize {
        let mut depth = 0usize;
        let mut quoted = false;
        let mut escaped = false;
        while i < raw.len() {
            let b = raw[i];
            if quoted {
                if escaped {
                    escaped = false;
                } else if b == b'\\' {
                    escaped = true;
                } else if b == b'"' {
                    quoted = false;
                }
            } else {
                match b {
                    b'"' => quoted = true,
                    b'[' | b'{' => depth += 1,
                    b']' | b'}' if depth > 0 => depth -= 1,
                    b',' | b'}' if depth == 0 => break,
                    _ => {}
                }
            }
            i += 1;
        }
        i
    }
    let mut i = 0;
    ws(raw, &mut i);
    if raw.get(i) != Some(&b'{') {
        return None;
    }
    i += 1;
    let mut out = Vec::new();
    loop {
        ws(raw, &mut i);
        if raw.get(i) == Some(&b'}') {
            break;
        }
        let mut stream = serde_json::Deserializer::from_slice(&raw[i..]).into_iter::<String>();
        let key = stream.next()?.ok()?;
        i += stream.byte_offset();
        ws(raw, &mut i);
        if raw.get(i) != Some(&b':') {
            return None;
        }
        i += 1;
        // The byte cap includes BOTH whitespace edges of the original value;
        // syntax scanning may skip whitespace without shortening this span.
        let start = i;
        ws(raw, &mut i);
        i = end(raw, i);
        out.push((key, &raw[start..i]));
        if raw.get(i) == Some(&b',') {
            i += 1;
        } else {
            break;
        }
    }
    Some(out)
}

/// Correlation scan only, never valid wire identity. Malformed numeric and
/// boolean aliases must revoke every actual owner they could name before map
/// decoding; strict envelopes still require a positive integer wire ID.
pub(super) fn id_candidate(raw: &[u8]) -> Option<i64> {
    if let Ok(id)=serde_json::from_slice::<i64>(raw) {return Some(id);}
    if let Ok(value)=serde_json::from_slice::<String>(raw) {return value.parse::<i64>().ok();}
    if let Ok(value)=serde_json::from_slice::<bool>(raw) {return Some(i64::from(value));}
    let value=serde_json::from_slice::<serde_json::Number>(raw).ok()?;
    let number=value.as_f64()?;
    if !number.is_finite() || number.fract()!=0.0 {return None;}
    let integer=number as i128;
    (integer>=i128::from(i64::MIN) && integer<=i128::from(i64::MAX)).then_some(integer as i64)
}

/// Phase belongs to the actual original record, including after Pending removal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Phase {
    Preview,
    Final,
}

/// Must run on every original frame, BEFORE `serde_json::Value` decoding.
/// The predicate recognizes ALL actual photo Pending/drain IDs of this Conn.
pub(super) fn check(raw: &[u8], photo_phase: impl Fn(i64) -> Option<Phase>) -> Option<Frame> {
    let fields = members(raw)?;
    let callback = fields.iter().any(|(key, value)| {
        key == "method"
            && serde_json::from_slice::<String>(value).ok().as_deref()
                == Some("sources.group_photo")
    });
    // Inspect every ORIGINAL id, so a duplicate cannot hide a correlated id
    // behind the last id chosen by Value. Callback request ids use a separate
    // direction; a real request may legitimately reuse our numeric parent id.
    let parent = fields
        .iter()
        .filter(|(key, _)| key == "id")
        .find_map(|(_, value)| {
            let id = serde_json::from_slice::<i64>(value).ok()?;
            Some((id, photo_phase(id)?))
        });
    // Every plugin-to-Core request has an independent id namespace, including
    // secrets requests. A method cannot disguise an actual result/error, but an
    // ordinary request without either member must not cancel a photo parent.
    let has_method = fields.iter().any(|(key, _)| key == "method");
    let has_completion = fields
        .iter()
        .any(|(key, _)| key == "result" || key == "error");
    let response = parent.is_some() && (!has_method || has_completion);
    if !callback && !response {
        return None;
    }
    let id = if response {
        parent.map(|(id, _)| RequestId::Number(id))
    } else {
        fields
            .iter()
            .find(|(key, _)| key == "id")
            .and_then(|(_, value)| serde_json::from_slice::<RequestId>(value).ok())
    };
    let valid = (|| {
        // Include nested objects, especially arbitrary error.data, before any
        // generic map can collapse duplicates.
        unique(raw).then_some(())?;
        let get = |key: &str| {
            fields
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, value)| *value)
        };
        if serde_json::from_slice::<String>(get("jsonrpc")?)
            .ok()?
            .as_str()
            != "2.0"
        {
            return None;
        }
        if response {
            if fields.len() != 3 || id.is_none() {
                return None;
            }
            if let Some(result) = get("result") {
                match parent?.1 {
                    Phase::Preview => {
                        group_photo::decode_preview_result(std::str::from_utf8(result).ok()?)
                            .ok()?;
                    }
                    Phase::Final => {
                        // Exact empty object, without Value conversion or a
                        // locally synthesized completion of malformed bodies.
                        members(result)?.is_empty().then_some(())?;
                    }
                }
            } else {
                let error = get("error")?;
                let error_fields = members(error)?;
                if error_fields
                    .iter()
                    .any(|(key, _)| !matches!(key.as_str(), "code" | "message" | "data"))
                {
                    return None;
                }
                serde_json::from_slice::<ErrorObject>(error).ok()?;
            }
        } else {
            if fields.len() != 4 || id.is_none() || get("params")?.len() > 65536 {
                return None;
            }
            serde_json::from_slice::<group_photo::SourcesGroupPhotoParams>(get("params")?).ok()?;
        }
        Some(())
    })()
    .is_some();
    if valid {
        return None;
    }
    Some(Frame::Invalid {
        id,
        reason: if response {
            "invalid original photo response frame"
        } else {
            "invalid original photo callback frame"
        }
        .into(),
    })
}

pub(super) fn unique(raw: &[u8]) -> bool {
    struct Unique;
    impl<'de> Deserialize<'de> for Unique {
        fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            struct Visitor;
            impl<'de> serde::de::Visitor<'de> for Visitor {
                type Value = Unique;
                fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                    f.write_str("unique JSON")
                }
                fn visit_map<A: serde::de::MapAccess<'de>>(
                    self,
                    mut map: A,
                ) -> Result<Unique, A::Error> {
                    let mut keys = std::collections::BTreeSet::new();
                    while let Some(key) = map.next_key::<String>()? {
                        if !keys.insert(key) {
                            return Err(serde::de::Error::custom("duplicate"));
                        }
                        map.next_value::<Unique>()?;
                    }
                    Ok(Unique)
                }
                fn visit_seq<A: serde::de::SeqAccess<'de>>(
                    self,
                    mut seq: A,
                ) -> Result<Unique, A::Error> {
                    while seq.next_element::<Unique>()?.is_some() {}
                    Ok(Unique)
                }
                fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Unique, E> {
                    Ok(Unique)
                }
                fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Unique, E> {
                    Ok(Unique)
                }
                fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<Unique, E> {
                    Ok(Unique)
                }
                fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Unique, E> {
                    Ok(Unique)
                }
                fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<Unique, E> {
                    Ok(Unique)
                }
                fn visit_unit<E: serde::de::Error>(self) -> Result<Unique, E> {
                    Ok(Unique)
                }
            }
            d.deserialize_any(Visitor)
        }
    }
    serde_json::from_slice::<Unique>(raw).is_ok()
}

/// Record only ORIGINAL strict upload capability metadata on the actual pending
/// initialize response. Invalid evidence disables upload support, never repairs it.
#[cfg(target_os = "linux")]
pub(super) fn initialize_upload(raw: &[u8], initialize: impl Fn(i64) -> bool) -> bool {
    let Some(top) = members(raw) else {
        return false;
    };
    fn get<'a>(fields: &[(String, &'a [u8])], key: &str) -> Option<&'a [u8]> {
        fields.iter().find(|(k, _)| k == key).map(|(_, v)| *v)
    }
    let checked = (|| {
        let id = serde_json::from_slice::<i64>(get(&top, "id")?).ok()?;
        if !initialize(id)
            || !unique(raw)
            || top.len() != 3
            || serde_json::from_slice::<String>(get(&top, "jsonrpc")?)
                .ok()?
                .as_str()
                != "2.0"
        {
            return None;
        }
        let result = members(get(&top, "result")?)?;
        let caps = members(get(&result, "capabilities")?)?;
        serde_json::from_slice::<group_photo::GroupPhotoUploadParams>(get(
            &caps,
            "group.photo.upload",
        )?)
        .ok()?;
        Some(())
    })();
    checked.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn preview() -> String {
        serde_json::json!({"jsonrpc":"2.0","id":7,"result":{"context":"a".repeat(32),
            "title":"Synthetic","kind":"supergroup","current":"absent","operation":"set",
            "source":{"size":1,"sha256":"b".repeat(64),"format":"png_rgb8_square_v1","width":160,"height":160}}}).to_string()
    }
    #[test]
    fn original_duplicate_and_raw_utf8_cap_precede_value_decoding() {
        let raw = preview();
        assert!(check(raw.as_bytes(), |id| (id == 7).then_some(Phase::Preview)).is_none());
        let duplicate = raw.replacen("\"width\":160", "\"width\":160,\"width\":160", 1);
        assert!(serde_json::from_str::<serde_json::Value>(&duplicate).is_ok());
        assert!(
            check(duplicate.as_bytes(), |id| (id == 7)
                .then_some(Phase::Preview))
            .is_some()
        );
        let oversized = raw.replacen(
            "\"result\":{",
            &format!("\"result\":{{{}", " ".repeat(131073)),
            1,
        );
        assert!(
            check(oversized.as_bytes(), |id| (id == 7)
                .then_some(Phase::Preview))
            .is_some()
        );
        // Unrelated existing protocol messages retain their original semantics.
        assert!(check(duplicate.as_bytes(), |_| None).is_none());
        for parent in ["true", "1.0", "\"1\"", "0", "-1", "9223372036854775808"] {
            let callback = format!(
                "{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"sources.group_photo\",\"params\":{{\"account_id\":\"owner\",\"parent_request_id\":{parent}}}}}"
            );
            assert!(check(callback.as_bytes(), |_| None).is_some());
        }
        let callback = r#"{"jsonrpc":"2.0","id":1,"method":"sources.group_photo","params":{"account_id":"owner","parent_request_id":7}}"#;
        assert!(check(callback.as_bytes(), |_| None).is_none());
        assert!(
            check(
                callback
                    .replace(
                        "\"parent_request_id\":7",
                        "\"parent_request_id\":7,\"parent_request_id\":7"
                    )
                    .as_bytes(),
                |_| None
            )
            .is_some()
        );
        assert!(
            check(
                callback
                    .replace(
                        "\"params\":{",
                        &format!("\"params\":{{{}", " ".repeat(65537))
                    )
                    .as_bytes(),
                |_| None
            )
            .is_some()
        );
    }
    #[test]
    fn original_value_spans_keep_both_whitespace_edges_at_exact_caps() {
        let raw = preview();
        let fields = members(raw.as_bytes()).unwrap();
        let body = fields.iter().find(|(key, _)| key == "result").unwrap().1;
        // Construct by original span so trailing whitespace belongs to result,
        // rather than the enclosing envelope or a nested object.
        let padded = format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":7,\"result\":{}{}   }}",
            " ".repeat(131072 - body.len() - 3),
            std::str::from_utf8(body).unwrap()
        );
        let fields = members(padded.as_bytes()).unwrap();
        assert_eq!(
            fields
                .iter()
                .find(|(key, _)| key == "result")
                .unwrap()
                .1
                .len(),
            131072
        );
        assert!(check(padded.as_bytes(), |id| (id == 7).then_some(Phase::Preview)).is_none());
        assert!(
            check(
                padded.replacen("\"result\":", "\"result\": ", 1).as_bytes(),
                |id| (id == 7).then_some(Phase::Preview)
            )
            .is_some()
        );
        assert!(
            check(
                raw.replacen(
                    "\"result\":",
                    &format!("\"result\":{}", " ".repeat(131073)),
                    1
                )
                .as_bytes(),
                |id| (id == 7).then_some(Phase::Preview)
            )
            .is_some()
        );

        let body = r#"{"account_id":"owner","parent_request_id":7}"#;
        let callback = format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"sources.group_photo\",\"params\":{}{}   }}",
            " ".repeat(65536 - body.len() - 3),
            body
        );
        let fields = members(callback.as_bytes()).unwrap();
        assert_eq!(
            fields
                .iter()
                .find(|(key, _)| key == "params")
                .unwrap()
                .1
                .len(),
            65536
        );
        assert!(check(callback.as_bytes(), |_| None).is_none());
        assert!(
            check(
                callback
                    .replacen("\"params\":", "\"params\": ", 1)
                    .as_bytes(),
                |_| None
            )
            .is_some()
        );
        assert!(
            check(
                callback
                    .replacen(
                        "\"params\":",
                        &format!("\"params\":{}", " ".repeat(65537)),
                        1
                    )
                    .as_bytes(),
                |_| None
            )
            .is_some()
        );
    }

    #[test]
    fn actual_final_phase_requires_original_exact_envelope_and_empty_result() {
        let phase = |id| (id == 7).then_some(Phase::Final);
        for valid in [
            r#"{"jsonrpc":"2.0","id":7,"result":{}}"#,
            r#"{"jsonrpc":"2.0","id":7,"result":  { }  }"#,
            r#"{"jsonrpc":"2.0","id":7,"error":{"code":-32602,"message":"synthetic refusal"}}"#,
            r#"{"jsonrpc":"2.0","id":7,"error":{"code":-32602,"message":"synthetic refusal","data":{"code":"INVALID_PARAMS","extra":{"known":1}}}}"#,
        ] {
            assert!(check(valid.as_bytes(), phase).is_none());
        }
        for invalid in [
            r#"{"jsonrpc":"2.0","id":7,"id":7,"result":{}}"#,
            r#"{"jsonrpc":"2.0","jsonrpc":"2.0","id":7,"result":{}}"#,
            r#"{"jsonrpc":"1.0","id":7,"result":{}}"#,
            r#"{"id":7,"result":{}}"#,
            r#"{"jsonrpc":"2.0","id":7,"result":{},"extra":true}"#,
            r#"{"jsonrpc":"2.0","id":7,"result":{"unexpected":true}}"#,
            r#"{"jsonrpc":"2.0","id":7,"result":null}"#,
            r#"{"jsonrpc":"2.0","id":7,"result":[]}"#,
            r#"{"jsonrpc":"2.0","id":7,"result":{},"error":{"code":1,"message":"x"}}"#,
            r#"{"jsonrpc":"2.0","id":7,"error":{"code":1.0,"message":"x"}}"#,
            r#"{"jsonrpc":"2.0","id":7,"error":{"code":1,"message":"x","unknown":true}}"#,
            r#"{"jsonrpc":"2.0","id":7,"error":{"code":1,"message":"x","data":{"code":"INTERNAL","extra":[{"x":1,"x":2}]}}}"#,
            r#"{"jsonrpc":"2.0","id":7,"id":8,"result":{}}"#,
            r#"{"jsonrpc":"2.0","id":7,"id":7.0,"result":{}}"#,
            r#"{"jsonrpc":"2.0","id":7,"id":"7","result":{}}"#,
            r#"{"jsonrpc":"2.0","id":7,"method":"sources.group_photo","result":{}}"#,
        ] {
            assert!(
                matches!(check(invalid.as_bytes(), phase), Some(Frame::Invalid { id: Some(RequestId::Number(7)), reason }) if reason == "invalid original photo response frame"),
                "{invalid}"
            );
            // Ordinary/removal RPC envelopes remain outside this boundary.
            assert!(
                check(invalid.as_bytes(), |_| None).is_none()
                    || invalid.contains("sources.group_photo")
            );
        }
        // Plugin request ids have independent direction and may coincide with
        // our host parent ids; a valid callback is still a callback.
        assert!(check(br#"{"jsonrpc":"2.0","id":7,"method":"sources.group_photo","params":{"account_id":"owner","parent_request_id":7}}"#, phase).is_none());
        // Ordinary secret callbacks share the same independent request-id
        // namespace as source callbacks. They never become parent completion.
        assert!(check(br#"{"jsonrpc":"2.0","id":7,"method":"secrets.get","params":{"account_id":"owner","key":"synthetic"}}"#, phase).is_none());
        assert!(
            matches!(check(br#"{"jsonrpc":"2.0","id":7,"method":"secrets.get","params":{},"result":{}}"#, phase), Some(Frame::Invalid { reason, .. }) if reason == "invalid original photo response frame")
        );
        // Numeric ids are interpreted strictly; strings/floats/bools do not
        // correlate to an actual record, nor become final completion evidence.
        for id in [
            "\"7\"",
            "7.0",
            "true",
            "null",
            "0",
            "-1",
            "9223372036854775808",
        ] {
            let raw = format!("{{\"jsonrpc\":\"1.0\",\"id\":{id},\"result\":{{}}}}");
            assert!(check(raw.as_bytes(), phase).is_none());
        }
    }

    #[test]
    fn envelope_aliases_and_nested_error_duplicates_never_become_proof() {
        let raw = preview();
        for bad in [
            raw.replacen("\"id\":7", "\"id\":7,\"id\":7", 1),
            raw.replacen(
                "\"jsonrpc\":\"2.0\"",
                "\"jsonrpc\":\"2.0\",\"extra\":true",
                1,
            ),
            raw.replacen("\"context\":", "\"context\":null,\"context\":", 1),
        ] {
            assert!(check(bad.as_bytes(), |id| (id == 7).then_some(Phase::Preview)).is_some());
        }
        assert!(!unique(br#"{"data":{"items":[{"x":1,"x":2}]}}"#));
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn only_actual_original_initialize_with_exact_upload_object_enables_service() {
        let raw=serde_json::json!({"jsonrpc":"2.0","id":3,"result":{"api_version":"1.8.0",
            "capabilities":{"group.photo.upload":{"source":"host_bytes_v1","image":"png_rgb8_square_v1","max_bytes":1048576}}}}).to_string();
        assert!(initialize_upload(raw.as_bytes(), |id| id == 3));
        assert!(!initialize_upload(raw.as_bytes(), |_| false));
        assert!(!initialize_upload(
            raw.replace(
                "\"max_bytes\":1048576",
                "\"max_bytes\":1048576,\"max_bytes\":1048576"
            )
            .as_bytes(),
            |_| true
        ));
        assert!(!initialize_upload(
            raw.replace(
                "\"max_bytes\":1048576",
                "\"max_bytes\":1048576,\"extra\":true"
            )
            .as_bytes(),
            |_| true
        ));
    }
}
