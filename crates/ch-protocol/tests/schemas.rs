//! Keeps `schemas/` and the Rust types in step:
//! - every example in `schemas/examples/` validates against its schema and round-trips
//!   through the typed structs byte-for-byte (modulo `null` ≡ absent);
//! - the registry, capability keys, event names and error codes exported by the crate equal
//!   the machine-readable lists in `schemas/`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use ch_protocol::methods::*;
use ch_protocol::*;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

const BASE: &str = "https://contacthub.dev/schemas/v1/";

fn schemas_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas")
}

fn read_json(p: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display())))
        .unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// Every schema file, keyed by `$id`.
struct Schemas(BTreeMap<String, Value>);

impl Schemas {
    fn load() -> Self {
        let mut map = BTreeMap::new();
        fn walk(dir: &Path, map: &mut BTreeMap<String, Value>) {
            for e in fs::read_dir(dir).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    if p.file_name().unwrap() != "examples" {
                        walk(&p, map);
                    }
                } else if p.extension().is_some_and(|x| x == "json") {
                    let v = read_json(&p);
                    let id = v["$id"]
                        .as_str()
                        .unwrap_or_else(|| panic!("{} has no $id", p.display()))
                        .to_owned();
                    assert!(id.starts_with(BASE), "{id} is not under {BASE}");
                    map.insert(id, v);
                }
            }
        }
        walk(&schemas_dir(), &mut map);
        Self(map)
    }

    fn validator(&self, reference: &str) -> jsonschema::Validator {
        let root = json!({"$schema": "https://json-schema.org/draft/2020-12/schema", "$ref": format!("{BASE}{reference}")});
        jsonschema::options()
            .with_retriever(Retriever(self.0.clone()))
            .build(&root)
            .unwrap_or_else(|e| panic!("building validator for {reference}: {e}"))
    }

    fn check(&self, reference: &str, instance: &Value, what: &str) {
        let v = self.validator(reference);
        let errors: Vec<String> = v
            .iter_errors(instance)
            .map(|e| format!("{} at {}", e, e.instance_path()))
            .collect();
        assert!(
            errors.is_empty(),
            "{what} does not match {reference}:\n  {}",
            errors.join("\n  ")
        );
    }

    fn get(&self, file: &str) -> &Value {
        &self.0[&format!("{BASE}{file}")]
    }

    /// Declaration lookup for registry gates, not instance validation. Draft2020
    /// `$ref` siblings and `allOf` may both contribute declared properties.
    /// Resolve only our already-loaded schema documents, without network/FS IO.
    fn has_property(&self, file: &str, schema: &Value, property: &str) -> Result<bool, String> {
        fn reference(document: &str, value: &str) -> Result<(String, String), String> {
            let (file, pointer) = value.split_once('#').unwrap_or((value, ""));
            if !pointer.is_empty() && !pointer.starts_with('/') {
                return Err("schema reference is not a JSON pointer".into());
            }
            let document = if file.is_empty() {
                document.to_owned()
            } else {
                let path = if let Some(path) = file.strip_prefix(BASE) {
                    path.to_owned()
                } else {
                    if file.contains(':') || file.starts_with('/') || file.contains('?') || file.contains('\\') {
                        return Err("schema reference leaves the loaded namespace".into());
                    }
                    let parent = document.strip_prefix(BASE).ok_or("unknown schema namespace")?
                        .rsplit_once('/').map_or("", |(parent, _)| parent);
                    format!("{parent}/{file}")
                };
                let mut parts = Vec::new();
                for part in path.split('/') {
                    match part {
                        "" | "." => {},
                        ".." => {parts.pop().ok_or("schema reference escapes namespace")?;},
                        part => parts.push(part),
                    }
                }
                format!("{BASE}{}", parts.join("/"))
            };
            Ok((document, pointer.to_owned()))
        }
        fn visit(schemas: &Schemas, document: &str, schema: &Value, property: &str,
            active: &mut BTreeSet<(String, String)>, remaining: &mut usize, depth: usize) -> Result<bool, String> {
            if depth >= 32 || *remaining == 0 {return Err("schema declaration traversal limit".into());}
            *remaining -= 1;
            let mut found = schema.get("properties").and_then(|p|p.get(property)).is_some();
            if let Some(value) = schema.get("$ref") {
                let key = reference(document, value.as_str().ok_or("non-string schema reference")?)?;
                if !active.insert(key.clone()) {return Err("cyclic schema declaration reference".into());}
                let target = schemas.0.get(&key.0).and_then(|root|root.pointer(&key.1))
                    .ok_or("missing schema declaration reference")?;
                let result = visit(schemas, &key.0, target, property, active, remaining, depth + 1);
                active.remove(&key);
                found |= result?;
            }
            if let Some(value) = schema.get("allOf") {
                for child in value.as_array().ok_or("non-array allOf")? {
                    found |= visit(schemas, document, child, property, active, remaining, depth + 1)?;
                }
            }
            Ok(found)
        }
        let mut remaining = 256;
        visit(self, &format!("{BASE}{file}"), schema, property, &mut BTreeSet::new(), &mut remaining, 0)
    }
}

#[test]
fn album_item_filename_is_optional_in_schema_and_rust_wire() {
    let schema = Schemas::load().validator("methods/messages.json#/$defs/messages.send_album.params");
    let old = json!({
        "account_id": "a", "chat_id": "c",
        "items": [{"path": "/tmp/first.jpg"}, {"path": "/tmp/staged-bytes"}]
    });
    let mut named = old.clone();
    named["items"][1]["filename"] = json!("Original clip.mp4");
    let mut nullable = old.clone();
    nullable["items"][1]["filename"] = Value::Null;
    for (input, expected) in [(&old, &old), (&named, &named), (&nullable, &old)] {
        assert!(schema.is_valid(input));
        let parsed: MessagesSendAlbumParams = serde_json::from_value(input.clone()).unwrap();
        assert_eq!(&serde_json::to_value(parsed).unwrap(), expected);
    }
    let mut invalid = old;
    invalid["items"][1]["filename"] = json!(17);
    assert!(!schema.is_valid(&invalid));
    assert!(serde_json::from_value::<MessagesSendAlbumParams>(invalid).is_err());
}

#[test]
fn gate_property_lookup_resolves_local_external_all_of_and_ref_siblings() {
    let file = "methods/a.json";
    let root = json!({"$defs":{
        "base":{"properties":{"local":{"type":"boolean"}}},
        "a/b~c":{"properties":{"escaped":{}}},
        "params":{"$ref":"#/$defs/base","properties":{"own":{}},"allOf":[
            {"$ref":"../dto/b.json#/$defs/shared"},{"$ref":"#/$defs/a~1b~0c"},
            {"$ref":"#/$defs/base"}]}
    }});
    let schemas = Schemas(BTreeMap::from([
        (format!("{BASE}{file}"), root.clone()),
        (format!("{BASE}dto/b.json"), json!({"$defs":{"shared":{"properties":{"remote":{}}}}})),
    ]));
    for property in ["own", "local", "remote", "escaped"] {
        assert_eq!(schemas.has_property(file, &root["$defs"]["params"], property), Ok(true));
    }
    // Neither additionalProperties nor required declares a property: typo gates
    // must still fail, even when their containing object accepts extra inputs.
    assert_eq!(schemas.has_property(file, &root["$defs"]["params"], "missing"), Ok(false));
    assert_eq!(schemas.has_property(file, &json!({"required":["missing"],"additionalProperties":true}), "missing"), Ok(false));
}

#[test]
fn gate_property_lookup_refuses_missing_invalid_and_cyclic_references() {
    let root = json!({"$defs":{"a":{"$ref":"#/$defs/b"},"b":{"$ref":"#/$defs/a"}}});
    let schemas = Schemas(BTreeMap::from([(format!("{BASE}methods/a.json"), root)]));
    for reference in ["#/$defs/missing", "missing.json#/$defs/x", "../../outside.json", "https://outside.invalid/x", "#anchor", "#/$defs/a"] {
        let value = json!({"properties":{"found":{}},"allOf":[{"$ref":reference}]});
        assert!(schemas.has_property("methods/a.json", &value, "found").is_err(), "{reference}");
    }
    assert!(schemas.has_property("methods/a.json", &json!({"$ref":false}), "found").is_err());
    assert!(schemas.has_property("methods/a.json", &json!({"allOf":{}}), "found").is_err());
}

#[test]
fn gate_property_lookup_has_finite_node_and_depth_budgets() {
    let schemas = Schemas(BTreeMap::new());
    let wide = json!({"allOf":vec![json!({});256]});
    assert!(schemas.has_property("methods/a.json", &wide, "missing").is_err());
    let mut deep = json!({"properties":{"found":{}}});
    for _ in 0..32 {deep = json!({"allOf":[deep]});}
    assert!(schemas.has_property("methods/a.json", &deep, "found").is_err());
}

#[test]
fn actual_shared_send_item_schema_declares_inherited_gate_parameters() {
    let schemas = Schemas::load();
    let file = "methods/stickers.json";
    for method in ["stickers.send", "gifs.send"] {
        let params = &schemas.get(file)["$defs"][format!("{method}.params")];
        for property in ["reply_to", "silent", "schedule_at"] {
            assert_eq!(schemas.has_property(file, params, property), Ok(true));
        }
        assert_eq!(schemas.has_property(file, params, "not_a_parameter"), Ok(false));
    }
}

struct Retriever(BTreeMap<String, Value>);

impl jsonschema::Retrieve for Retriever {
    fn retrieve(
        &self,
        uri: &jsonschema::Uri<String>,
    ) -> Result<Value, Box<dyn std::error::Error + Send + Sync>> {
        let key = uri.as_str().split('#').next().unwrap();
        self.0
            .get(key)
            .cloned()
            .ok_or_else(|| format!("unknown schema {key}").into())
    }
}

/// `null` and absent are equivalent (§8.4); emitters omit, so strip nulls before comparing.
fn strip_nulls(v: &Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(
            m.iter()
                .filter(|(_, v)| !v.is_null())
                .map(|(k, v)| (k.clone(), strip_nulls(v)))
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(strip_nulls).collect()),
        other => other.clone(),
    }
}

/// `back` must carry every value of `original` unchanged; the only keys it may add are the
/// spec's non-nullable defaults (`false` / `0`), which an emitter may write or omit (§8.4).
fn assert_same_modulo_defaults(original: &Value, back: &Value, what: &str, path: &str) {
    match (original, back) {
        (Value::Object(o), Value::Object(b)) => {
            for (k, ov) in o {
                let bv = b
                    .get(k)
                    .unwrap_or_else(|| panic!("{what}: {path}/{k} was dropped"));
                assert_same_modulo_defaults(ov, bv, what, &format!("{path}/{k}"));
            }
            for (k, bv) in b {
                if !o.contains_key(k) {
                    assert!(
                        *bv == Value::Bool(false) || *bv == json!(0),
                        "{what}: {path}/{k} = {bv} appeared and is not a spec default"
                    );
                }
            }
        }
        (Value::Array(o), Value::Array(b)) => {
            assert_eq!(o.len(), b.len(), "{what}: {path} length");
            for (i, (ov, bv)) in o.iter().zip(b).enumerate() {
                assert_same_modulo_defaults(ov, bv, what, &format!("{path}/{i}"));
            }
        }
        _ => assert_eq!(original, back, "{what}: {path}"),
    }
}

fn roundtrip<T: DeserializeOwned + Serialize + PartialEq + std::fmt::Debug>(
    original: &Value,
    what: &str,
) -> Value {
    let typed: T = serde_json::from_value(original.clone()).unwrap_or_else(|e| {
        panic!(
            "{what}: deserialising into {}: {e}",
            std::any::type_name::<T>()
        )
    });
    let back = serde_json::to_value(&typed).unwrap();
    assert_same_modulo_defaults(&strip_nulls(original), &back, what, "");
    let again: T = serde_json::from_value(back.clone()).unwrap();
    assert_eq!(typed, again, "{what}: second pass differs");
    back
}

/// Round-trips a frame whose params are an event: Notification/Request<Value> + Event.
fn roundtrip_event_frame(original: &Value, what: &str) -> Value {
    let env: Envelope = serde_json::from_value(original.clone()).unwrap();
    let (method, params) = match &env {
        Envelope::Notification(n) => (n.method.clone(), n.params.clone().unwrap()),
        Envelope::Request(r) => (r.method.clone(), r.params.clone().unwrap()),
        other => panic!("{what}: not an event frame: {other:?}"),
    };
    let event = Event::from_params(&method, params)
        .unwrap_or_else(|| panic!("{what}: unknown event {method}"))
        .unwrap();
    assert_eq!(event.name(), method);
    let mut back = original.clone();
    back["params"] = event.to_params();
    assert_same_modulo_defaults(&strip_nulls(original), &back, what, "");
    back
}

#[test]
fn examples_validate_and_round_trip() {
    let schemas = Schemas::load();
    let dir = schemas_dir().join("examples");
    let index = read_json(&dir.join("index.json"));
    let index = index.as_array().unwrap();
    assert!(index.len() >= 10);
    let mut seen = 0;
    for entry in index {
        let file = entry["file"].as_str().unwrap();
        let original = read_json(&dir.join(file));
        schemas.check(entry["schema"].as_str().unwrap(), &original, file);
        if let Some(s) = entry["params_schema"].as_str() {
            schemas.check(s, &original["params"], &format!("{file} params"));
        }
        if let Some(s) = entry["result_schema"].as_str() {
            schemas.check(s, &original["result"], &format!("{file} result"));
        }
        let back = match entry["type"].as_str().unwrap() {
            "Manifest" => {
                let m: Manifest = serde_json::from_value(original.clone()).unwrap();
                m.validate().unwrap();
                assert!(m.is_compatible());
                roundtrip::<Manifest>(&original, file)
            }
            "Request<InitializeParams>" => roundtrip::<Request<InitializeParams>>(&original, file),
            "Response<InitializeResult>" => {
                let r: Response<InitializeResult> =
                    serde_json::from_value(original.clone()).unwrap();
                let init = r.into_result().unwrap();
                assert!(init.capabilities.has("edit"));
                assert!(!init.capabilities.has("sign_out"));
                assert_eq!(
                    init.capabilities
                        .params::<capabilities::WindowParams>("edit")
                        .unwrap()
                        .unwrap()
                        .window_seconds,
                    Some(172_800)
                );
                assert_eq!(
                    init.capabilities
                        .params::<capabilities::ReactionsSetParams>("reactions.who")
                        .unwrap()
                        .unwrap()
                        .max,
                    None
                );
                assert_eq!(
                    init.capabilities.unknown_keys().count(),
                    0,
                    "vendor x- keys are not 'unknown'"
                );
                roundtrip::<Response<InitializeResult>>(&original, file)
            }
            "Request<AccountStartParams>" => {
                roundtrip::<Request<AccountStartParams>>(&original, file)
            }
            "Request<MessagesSendParams>" => {
                roundtrip::<Request<MessagesSendParams>>(&original, file)
            }
            "Response<MessageResult>" => roundtrip::<Response<MessageResult>>(&original, file),
            "Message" => roundtrip::<dto::Message>(&original, file),
            "Conversation" => roundtrip::<dto::Conversation>(&original, file),
            "Notification<Event>" | "Request<Event>" => roundtrip_event_frame(&original, file),
            "Response<Empty>" => {
                let r: Response<Empty> = serde_json::from_value(original.clone()).unwrap();
                let err = r.into_result().unwrap_err();
                assert_eq!(
                    err.code().numeric(),
                    err.code,
                    "{file}: numeric code mirrors data.code"
                );
                roundtrip::<Response<Empty>>(&original, file)
            }
            "Notification<CancelParams>" => {
                roundtrip::<Notification<CancelParams>>(&original, file)
            }
            other => panic!("{file}: no round-trip arm for type {other}"),
        };
        // What we emit must be valid too.
        schemas.check(
            entry["schema"].as_str().unwrap(),
            &back,
            &format!("{file} (re-serialised)"),
        );
        // And every frame parses as an Envelope.
        if original.get("jsonrpc").is_some() {
            let env: Envelope = serde_json::from_value(original.clone()).unwrap();
            let expect = entry["schema"]
                .as_str()
                .unwrap()
                .rsplit('/')
                .next()
                .unwrap();
            let got = match env {
                Envelope::Request(_) => "Request",
                Envelope::Notification(_) => "Notification",
                Envelope::Success(_) => "SuccessResponse",
                Envelope::Error(_) => "ErrorResponse",
            };
            assert_eq!(got, expect, "{file}: envelope variant");
        }
        seen += 1;
    }
    // Every example file is indexed.
    let files = fs::read_dir(&dir)
        .unwrap()
        .filter(|e| e.as_ref().unwrap().file_name() != "index.json")
        .count();
    assert_eq!(
        files, seen,
        "every file in schemas/examples/ must be listed in index.json"
    );
}

#[test]
fn registry_matches_schema() {
    let schemas = Schemas::load();
    let reg = schemas.get("methods/registry.json");
    assert_eq!(reg["api_version"], API_VERSION);
    assert_eq!(reg["cancel"], CANCEL_METHOD);
    assert_eq!(
        reg["default_timeout_seconds"].as_u64().unwrap() as u32,
        DEFAULT_TIMEOUT_SECONDS
    );
    let rows = reg["methods"].as_array().unwrap();
    assert_eq!(rows.len(), METHODS.len());
    for (row, m) in rows.iter().zip(METHODS) {
        assert_eq!(row["name"], m.name);
        assert_eq!(row["schema"], m.schema);
        assert_eq!(
            serde_json::to_value(m.direction).unwrap(),
            row["direction"],
            "{}",
            m.name
        );
        let cap = row["capability"].as_str().unwrap();
        assert_eq!(
            m.capability,
            (cap != "required").then_some(cap),
            "{}",
            m.name
        );
        assert_eq!(
            m.timeout_seconds,
            row.get("timeout_seconds")
                .and_then(Value::as_u64)
                .map_or(DEFAULT_TIMEOUT_SECONDS, |t| t as u32),
            "{}",
            m.name
        );
        assert_eq!(
            m.progress,
            row.get("progress")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            "{}",
            m.name
        );
        // Gated parameters: same rows, same order, every capability known, every path a
        // real parameter (the first segment is a property of `<method>.params`).
        let gated: Vec<Value> = m
            .gated_params
            .iter()
            .map(|g| {
                let mut row = json!({"param": g.param, "capability": g.capability});
                match g.equals {
                    Some(GatedValue::Str(v)) => row["equals"] = json!(v),
                    Some(GatedValue::Bool(v)) => row["equals"] = json!(v),
                    None => {}
                }
                assert!(
                    CapabilityKey::from(g.capability).is_known(),
                    "{}: gated capability {} unknown",
                    m.name,
                    g.capability
                );
                row
            })
            .collect();
        assert_eq!(
            Value::Array(gated),
            row.get("gated_params").cloned().unwrap_or(json!([])),
            "{} gated_params",
            m.name
        );
        // params + result schemas exist for the method.
        let filename = format!("methods/{}", m.schema);
        let file = schemas.get(&filename);
        for g in m.gated_params {
            let first = g.param.split('.').next().unwrap().trim_end_matches("[]");
            assert!(
                schemas.has_property(&filename, &file["$defs"][format!("{}.params", m.name)], first)
                    .unwrap_or_else(|error|panic!("{}: {} schema lookup: {error}", m.name, g.param)),
                "{}: gated param {} is not a parameter",
                m.name,
                g.param
            );
        }
        assert!(
            file["$defs"].get(format!("{}.params", m.name)).is_some(),
            "{}.params missing in {}",
            m.name,
            m.schema
        );
        assert!(
            file["$defs"].get(format!("{}.result", m.name)).is_some(),
            "{}.result missing in {}",
            m.name,
            m.schema
        );
        // The gating capability is a known key.
        if let Some(c) = m.capability {
            assert!(
                CapabilityKey::from(c).is_known(),
                "{}: capability {c} is not in CapabilityKey",
                m.name
            );
        }
        assert_eq!(method(m.name), Some(m));
    }
    let required: Vec<&str> = METHODS
        .iter()
        .filter(|m| m.capability.is_none() && m.direction == CallDirection::CoreToPlugin)
        .map(|m| m.name)
        .collect();
    assert_eq!(required, REQUIRED_METHODS);
    let events: Vec<&str> = reg["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(events, EVENT_NAMES);
    let event_enum: Vec<&str> = schemas.get("events.json")["$defs"]["EventName"]["enum"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(event_enum, EVENT_NAMES);
    for e in EVENT_NAMES {
        assert!(
            schemas.get("events.json")["$defs"].get(e).is_some(),
            "events.json has no $defs/{e}"
        );
    }
}

#[test]
fn capability_keys_match_schema() {
    let schemas = Schemas::load();
    let caps = schemas.get("capabilities.json");
    let keys: Vec<&str> = caps["$defs"]["CapabilityKey"]["enum"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(keys, CapabilityKey::KNOWN);
    let properties = caps["$defs"]["Capabilities"]["properties"].as_object().unwrap();
    // Explicit boolean-only properties are known flags, not parameter objects.
    let mut boolean_only: Vec<&str> = properties
        .iter()
        .filter(|(_, definition)| definition["type"] == "boolean")
        .map(|(key, _)| key.as_str())
        .collect();
    boolean_only.sort_unstable();
    let expected_boolean_only = [
        "chat.reorder_pinned.preview",
        "folders.rules.preview",
        "group.create.preview",
        "group.join_by_link.preview",
        "join_requests.preview",
        "media.download_bounded",
        "media.download_bounded_http",
        "members.admin.preview",
        "members.ban.preview",
        "members.invite.preview",
        "send.schedule_album",
        "send.schedule_file",
        "sign_out.preview",
    ];
    assert_eq!(boolean_only, expected_boolean_only);
    let parameterised: Vec<&str> = properties
        .iter()
        .filter(|(_, definition)| definition["type"] != "boolean")
        .map(|(key, _)| key.as_str())
        .collect();
    let ours: Vec<&str> = capabilities::PARAMETERISED
        .iter()
        .map(|(k, _)| *k)
        .collect();
    assert_eq!(parameterised, ours);
    for key in expected_boolean_only {
        assert!(!ours.contains(&key));
    }
    // Existing flags accept true; API1.8 upload requires its exact closed object.
    let mut all = Capabilities::new();
    for k in CapabilityKey::KNOWN {
        if *k != "group.photo.upload" { all.enable(k); }
    }
    all.enable_with("group.photo.upload", &json!({"source":"host_bytes_v1", "image":"png_rgb8_square_v1", "max_bytes":1048576}));
    schemas.check(
        "capabilities.json#/$defs/Capabilities",
        &serde_json::to_value(&all).unwrap(),
        "all-true capabilities",
    );
    let mut with_params = Capabilities::new();
    with_params.enable_with("edit", &capabilities::WindowParams::default());
    with_params.enable_with(
        "send.file",
        &capabilities::SendFileParams {
            max_bytes: Some(1),
            mp4_video: Some(true),
            source_release: Some("on_success".into()),
        },
    );
    with_params.enable_with("polls.create", &capabilities::PollsCreateParams::default());
    with_params.enable_with("x-fake.thing", &json!({"a": 1}));
    schemas.check(
        "capabilities.json#/$defs/Capabilities",
        &serde_json::to_value(&with_params).unwrap(),
        "parameterised capabilities",
    );
    assert!(with_params.has("x-fake.thing"));
}

#[test]
fn error_codes_match_schema() {
    let schemas = Schemas::load();
    let errs = &schemas.get("errors.json")["$defs"];
    let codes: Vec<&str> = errs["KnownErrorCode"]["enum"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(codes, ErrorCode::KNOWN);
    let numeric: Vec<i64> = errs["KnownNumericCode"]["enum"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_i64().unwrap())
        .collect();
    let ours: Vec<i64> = ErrorCode::KNOWN
        .iter()
        .map(|c| ErrorCode::from(*c).numeric())
        .collect();
    assert_eq!(numeric, ours, "numeric codes in table order");
    for c in ErrorCode::KNOWN {
        let code = ErrorCode::from(*c);
        assert_eq!(ErrorCode::from_numeric(code.numeric()), Some(code.clone()));
        let obj = if code == ErrorCode::FloodWait {
            ErrorObject::flood_wait(1)
        } else {
            ErrorObject::new(code, "x")
        };
        schemas.check(
            "errors.json#/$defs/ErrorObject",
            &serde_json::to_value(&obj).unwrap(),
            c,
        );
    }
    schemas.check(
        "errors.json#/$defs/ErrorObject",
        &serde_json::to_value(ErrorObject::flood_wait(3)).unwrap(),
        "flood_wait",
    );
    schemas.check(
        "errors.json#/$defs/ErrorObject",
        &serde_json::to_value(ErrorObject::not_supported("send.ttl")).unwrap(),
        "not_supported",
    );
    // The enum is open (§13, §18): a code from a later minor version validates, and so does
    // what this crate emits for it (numeric INTERNAL, string kept).
    let newer = json!({"code": -32010, "message": "later", "data": {"code": "SOMETHING_NEW"}});
    schemas.check("errors.json#/$defs/ErrorObject", &newer, "unknown code validates");
    let e: ErrorObject = serde_json::from_value(newer).unwrap();
    assert_eq!(e.code(), ErrorCode::Internal);
    schemas.check(
        "errors.json#/$defs/ErrorObject",
        &serde_json::to_value(ErrorObject::new(ErrorCode::from("SOMETHING_NEW"), "x")).unwrap(),
        "unknown code emitted",
    );
    assert!(
        schemas
            .validator("errors.json#/$defs/ErrorData")
            .validate(&json!({"code": ""}))
            .is_err(),
        "an empty code is not a code"
    );
}

#[test]
fn partial_updates_add_nothing() {
    // §8.4: Conversation, Topic and Message are merge-updated; a partial update must come
    // out of the typed structs exactly as it went in — no `false`/`0` for absent fields.
    let schemas = Schemas::load();
    let cases = [
        (
            "dto/conversation.json#/$defs/Conversation",
            json!({"id": "c1", "kind": "group", "unread_count": 3}),
            json!({"id": "c1", "kind": "group", "archived": true, "pinned": false}),
        ),
        (
            "dto/topic.json#/$defs/Topic",
            json!({"id": "t1", "chat_id": "c1", "title": "General", "closed": true}),
            json!({"id": "t1", "chat_id": "c1", "title": "General", "unread_count": 0}),
        ),
        (
            "dto/message.json#/$defs/Message",
            json!({"id": "m1", "chat_id": "c1", "direction": "in", "sent_at": "2026-01-01T00:00:00.000Z", "is_pinned": true}),
            json!({"id": "m1", "chat_id": "c1", "direction": "in", "sent_at": "2026-01-01T00:00:00.000Z", "edited": true, "text": "v2"}),
        ),
    ];
    for (schema, a, b) in cases {
        for v in [a, b] {
            schemas.check(schema, &v, "partial update validates");
            let back = match schema {
                s if s.contains("conversation") => {
                    serde_json::to_value(serde_json::from_value::<dto::Conversation>(v.clone()).unwrap())
                }
                s if s.contains("topic") => {
                    serde_json::to_value(serde_json::from_value::<dto::Topic>(v.clone()).unwrap())
                }
                _ => serde_json::to_value(serde_json::from_value::<dto::Message>(v.clone()).unwrap()),
            }
            .unwrap();
            assert_eq!(back, v, "{schema}: a partial update round-trips unchanged");
        }
    }
}

#[test]
fn every_schema_builds() {
    // Each $defs entry compiles as a validator (catches broken $refs anywhere in the tree).
    let schemas = Schemas::load();
    for (id, schema) in &schemas.0 {
        let file = id.strip_prefix(BASE).unwrap();
        schemas.validator(file);
        if let Some(defs) = schema.get("$defs").and_then(Value::as_object) {
            for name in defs.keys() {
                schemas.validator(&format!("{file}#/$defs/{name}"));
            }
        }
    }
}

#[test]
fn dto_defaults_validate() {
    // A minimal Message/Conversation built in Rust is valid on the wire.
    let schemas = Schemas::load();
    let m = dto::Message {
        id: "1".into(),
        chat_id: "c".into(),
        direction: dto::Direction::Out,
        sent_at: Timestamp::parse("2026-10-19T14:03:27.512Z").unwrap(),
        text: Some("hi".into()),
        ..minimal_message()
    };
    schemas.check(
        "dto/message.json#/$defs/Message",
        &serde_json::to_value(&m).unwrap(),
        "minimal message",
    );
}

fn minimal_message() -> dto::Message {
    serde_json::from_value(
        json!({"id": "x", "chat_id": "y", "direction": "in", "sent_at": "2026-01-01T00:00:00Z"}),
    )
    .unwrap()
}

#[test]
fn envelope_method_names_include_the_v1_vendor_namespace() {
    let validator = Schemas::load().validator("jsonrpc.json#/$defs/Message");
    let valid = |name: &str| validator.is_valid(&json!({"jsonrpc":"2.0","method":name}));
    for name in [
        "x-demo_chat.export_chat",
        "x-demo.events.ready",
        "ping",
        "$/cancelRequest",
    ] {
        assert!(valid(name), "{name}");
    }
    for name in [
        "x-a.foo",
        "x-2demo.ready",
        "x-demo.",
        "x-demo.bad-name",
        "x-demo..ready",
    ] {
        assert!(!valid(name), "{name}");
    }
}

#[test]
fn media_download_size_limit_is_optional_and_bounded() {
    let schema = Schemas::load();
    let validator = schema.validator("methods/media.json#/$defs/media.download.params");
    let mut request = json!({"account_id":"a","chat_id":"c","message_id":"m","what":"full"});
    assert!(validator.is_valid(&request));
    for size in [json!(null), json!(1), json!(2_147_483_648_u64)] {
        request["max_bytes"] = size;
        assert!(validator.is_valid(&request));
    }
    for size in [json!(0), json!(-1), json!(2_147_483_649_u64), json!(true)] {
        request["max_bytes"] = size;
        assert!(!validator.is_valid(&request));
    }
}

#[test]
fn scheduling_capabilities_are_known_booleans() {
    let schema = Schemas::load();
    let validator = schema.validator("capabilities.json#/$defs/Capabilities");
    for (key, capability) in [
        ("send.schedule_file", CapabilityKey::SendScheduleFile),
        ("send.schedule_album", CapabilityKey::SendScheduleAlbum),
    ] {
        assert_eq!(CapabilityKey::from(key), capability);
        let wire = |value| {
            let mut capabilities = serde_json::Map::new();
            capabilities.insert(key.into(), value);
            Value::Object(capabilities)
        };
        for value in [json!(false), json!(true)] {
            assert!(validator.is_valid(&wire(value)));
        }
        for value in [json!(null), json!(1), json!({})] {
            assert!(!validator.is_valid(&wire(value)));
        }
    }
}

#[test]
fn source_release_schema_is_open_but_does_not_accept_malformed_known_shapes() {
    let validator = Schemas::load().validator("capabilities.json#/$defs/Capabilities");
    for value in [
        json!(true),
        json!(false),
        json!({}),
        json!({"source_release":"on_success"}),
        json!({"source_release":"future", "future_param":true}),
    ] {
        assert!(validator.is_valid(&json!({"send.file":value})), "{value}");
    }
    for malformed in [json!(null), json!(1), json!(false), json!([]), json!({})] {
        let wire = json!({"send.file":{"source_release":malformed}});
        assert!(
            !validator.is_valid(&wire),
            "known non-string promise shapes fail conformance"
        );
        let runtime: Capabilities = serde_json::from_value(wire).unwrap();
        assert!(runtime.has("send.file"));
        assert!(!runtime.file_source_released_on_success());
    }
}

#[test]
fn members_preview_schema_requires_exact_fields_nulls_and_closed_literals() {
    let schemas = Schemas::load();
    let params = schemas.validator("methods/groups.json#/$defs/members.preview_invite.params");
    let result = schemas.validator("methods/groups.json#/$defs/members.preview_invite.result");
    for (validator, value) in [
        (&params, json!({"account_id":"a","chat_id":"group","user_id":"42"})),
        (&result, json!({"chat_id":"group","user_id":"42","title":null,"user_label":null,
            "kind":null,"eligibility":"unavailable","can_invite":false})),
    ] {
        assert!(validator.is_valid(&value));
        for field in value.as_object().unwrap().keys() {
            let mut missing = value.clone();
            missing.as_object_mut().unwrap().remove(field);
            assert!(!validator.is_valid(&missing), "missing {field}");
        }
        for extra in [Value::Null, json!(false), json!([]), json!({})] {
            let mut foreign = value.clone();
            foreign["extra"] = extra;
            assert!(!validator.is_valid(&foreign));
        }
    }
    let good = json!({"chat_id":"group","user_id":"42","title":"Group","user_label":"Person",
        "kind":"basicGroup","eligibility":"eligible","can_invite":true});
    for kind in ["basicGroup", "supergroup"] {
        for eligibility in ["eligible", "already_member", "unavailable"] {
            let mut value = good.clone();
            value["kind"] = json!(kind);
            value["eligibility"] = json!(eligibility);
            assert!(result.is_valid(&value));
        }
    }
    for (field, bad) in [("kind", json!("channel")), ("eligibility", json!("future")),
        ("can_invite", json!(0)), ("title", json!({})), ("user_label", json!(42))] {
        let mut value = good.clone();
        value[field] = bad;
        assert!(!result.is_valid(&value), "{field}");
    }
    let caps = schemas.validator("capabilities.json#/$defs/Capabilities");
    for flag in [json!(true), json!(false)] {
        assert!(caps.is_valid(&json!({"members.invite.preview":flag})));
    }
    for flag in [Value::Null, json!({}), json!(1)] {
        assert!(!caps.is_valid(&json!({"members.invite.preview":flag})));
    }
    // Existing methods keep their open fields and frozen shapes.
    let old = schemas.validator("methods/groups.json#/$defs/members.invite.params");
    assert!(old.is_valid(&json!({"account_id":"a","chat_id":"group","user_ids":["42"],"future":true})));
}

#[test]
fn members_ban_preview_schema_requires_exact_fields_nulls_and_closed_literals() {
    let schemas = Schemas::load();
    let params = schemas.validator("methods/groups.json#/$defs/members.preview_ban.params");
    let result = schemas.validator("methods/groups.json#/$defs/members.preview_ban.result");
    for (validator, value) in [
        (&params, json!({"account_id":"a","chat_id":"group","user_id":"42"})),
        (&result, json!({"chat_id":"group","user_id":"42","title":null,"user_label":null,
            "kind":null,"state":"unavailable","can_set":false})),
    ] {
        assert!(validator.is_valid(&value));
        for field in value.as_object().unwrap().keys() {
            let mut missing = value.clone();
            missing.as_object_mut().unwrap().remove(field);
            assert!(!validator.is_valid(&missing), "missing {field}");
        }
        for extra in [Value::Null, json!(false), json!([]), json!({})] {
            let mut foreign = value.clone();
            foreign["extra"] = extra;
            assert!(!validator.is_valid(&foreign));
        }
    }
    let good = json!({"chat_id":"group","user_id":"42","title":"Group","user_label":"Person",
        "kind":"supergroup","state":"member","can_set":true});
    assert!(result.is_valid(&good));
    for state in ["member", "permanently_banned", "unavailable"] {
        let mut value = good.clone();
        value["state"] = json!(state);
        assert!(result.is_valid(&value));
    }
    for (field, bad) in [("kind", json!("channel")), ("kind", json!("basicGroup")), ("state", json!("future")),
        ("can_set", json!(0)), ("title", json!({})), ("user_label", json!(42))] {
        let mut value = good.clone();
        value[field] = bad;
        assert!(!result.is_valid(&value), "{field}");
    }
    let caps = schemas.validator("capabilities.json#/$defs/Capabilities");
    for flag in [json!(true), json!(false)] {
        assert!(caps.is_valid(&json!({"members.ban.preview":flag})));
    }
    for flag in [Value::Null, json!({}), json!({"enabled":true}), json!(1), json!("true")] {
        assert!(!caps.is_valid(&json!({"members.ban.preview":flag})));
    }
    // Existing methods keep their open fields and frozen shapes.
    let old = schemas.validator("methods/groups.json#/$defs/members.ban.params");
    assert!(old.is_valid(&json!({"account_id":"a","chat_id":"group","user_id":"42","banned":true,"future":true})));
}

#[test]
fn members_admin_preview_schema_requires_exact_fields_nulls_and_closed_literals() {
    let schemas = Schemas::load();
    let params = schemas.validator("methods/groups.json#/$defs/members.preview_admin.params");
    let result = schemas.validator("methods/groups.json#/$defs/members.preview_admin.result");
    for (validator, value) in [
        (&params, json!({"account_id":"a","chat_id":"group","user_id":"42"})),
        (&result, json!({"chat_id":"group","user_id":"42","title":null,"user_label":null,
            "kind":null,"state":"unavailable","rights":null,"grantable":null,"rank":null,"can_set":false,"can_demote":false})),
    ] {
        assert!(validator.is_valid(&value));
        for field in value.as_object().unwrap().keys() {
            let mut missing = value.clone();
            missing.as_object_mut().unwrap().remove(field);
            assert!(!validator.is_valid(&missing), "missing {field}");
        }
        for extra in [Value::Null, json!(false), json!([]), json!({})] {
            let mut foreign = value.clone();
            foreign["extra"] = extra;
            assert!(!validator.is_valid(&foreign));
        }
    }
    let good = json!({"chat_id":"group","user_id":"42","title":"Group","user_label":"Person",
        "kind":"supergroup","state":"member","rights":null,"grantable":null,"rank":null,"can_set":true,"can_demote":false});
    assert!(result.is_valid(&good));
    for state in ["member", "admin", "unavailable"] {
        let mut value = good.clone();
        value["state"] = json!(state);
        assert!(result.is_valid(&value));
    }
    for (field, bad) in [("kind", json!("channel")), ("kind", json!("basicGroup")), ("state", json!("future")),
        ("can_set", json!(0)), ("can_demote", json!(1)), ("rank", json!(false)), ("rights", json!([])), ("title", json!({})), ("user_label", json!(42))] {
        let mut value = good.clone();
        value[field] = bad;
        assert!(!result.is_valid(&value), "{field}");
    }
    let caps = schemas.validator("capabilities.json#/$defs/Capabilities");
    for flag in [json!(true), json!(false)] {
        assert!(caps.is_valid(&json!({"members.admin.preview":flag})));
    }
    for flag in [Value::Null, json!({}), json!({"enabled":true}), json!(1), json!("true")] {
        assert!(!caps.is_valid(&json!({"members.admin.preview":flag})));
    }
    let rights = schemas.validator("methods/groups.json#/$defs/AdminRights");
    let good_rights = json!({"change_info":false,"delete_messages":false,"ban_users":false,"invite_users":false,
        "pin_messages":false,"add_admins":false,"manage_call":false,"manage_topics":false});
    assert!(rights.is_valid(&good_rights));
    for field in good_rights.as_object().unwrap().keys() {
        let mut missing = good_rights.clone();
        missing.as_object_mut().unwrap().remove(field);
        assert!(!rights.is_valid(&missing));
        for bad in [Value::Null, json!(0), json!(1), json!("false"), json!({}), json!([])] {
            let mut value = good_rights.clone();
            value[field] = bad;
            assert!(!rights.is_valid(&value));
            for name in ["rights", "grantable"] {
                let mut preview = good.clone();
                preview[name] = value.clone();
                assert!(!result.is_valid(&preview));
            }
        }
    }
    for field in ["rights", "grantable"] {
        let mut value = good.clone();
        value[field] = good_rights.clone();
        assert!(result.is_valid(&value));
        value[field]["other"] = json!(true);
        assert!(!result.is_valid(&value));
    }
    // Existing methods keep their open fields and frozen shapes.
    let old = schemas.validator("methods/groups.json#/$defs/members.set_admin.params");
    assert!(old.is_valid(&json!({"account_id":"a","chat_id":"group","user_id":"42","admin":true,"future":true})));
}

#[test]
fn join_request_preview_schema_requires_exact_fields_nulls_and_closed_literals() {
    let schemas = Schemas::load();
    let params = schemas.validator("methods/groups.json#/$defs/join_requests.preview_answer.params");
    let result = schemas.validator("methods/groups.json#/$defs/join_requests.preview_answer.result");
    let unavailable = json!({"chat_id":"group","user_id":"42","title":null,"user_label":null,
        "kind":null,"state":"unavailable","requested_at":null,"about":null,
        "can_approve":false,"can_decline":false});
    for (validator, value) in [
        (&params, json!({"account_id":"a","chat_id":"group","user_id":"42"})),
        (&result, unavailable.clone()),
    ] {
        assert!(validator.is_valid(&value));
        for field in value.as_object().unwrap().keys() {
            let mut missing = value.clone();
            missing.as_object_mut().unwrap().remove(field);
            assert!(!validator.is_valid(&missing), "missing {field}");
        }
        for field in ["extra", "link", "hash", "proof", "dry_run"] {
            let mut foreign = value.clone();
            foreign[field] = Value::Null;
            assert!(!validator.is_valid(&foreign));
        }
    }
    for state in ["pending", "already_member", "unavailable"] {
        let mut value = unavailable.clone();
        value["state"] = json!(state);
        assert!(result.is_valid(&value));
    }
    let good = json!({"chat_id":"group","user_id":"42","title":"Group","user_label":"Person",
        "kind":"supergroup","state":"pending","requested_at":"2026-12-02T10:20:30.000Z",
        "about":"Literal request bio","can_approve":true,"can_decline":true});
    assert!(result.is_valid(&good));
    for (field, bad) in [
        ("kind", json!("channel")), ("kind", json!("basicGroup")), ("state", json!("future")),
        ("can_approve", json!(0)), ("can_decline", json!("false")), ("can_decline", Value::Null),
        ("requested_at", json!(123)), ("about", json!({})), ("title", json!({})), ("user_label", json!(42)),
    ] {
        let mut value = good.clone();
        value[field] = bad;
        assert!(!result.is_valid(&value), "{field}");
    }
    let caps = schemas.validator("capabilities.json#/$defs/Capabilities");
    for flag in [json!(true), json!(false)] {
        assert!(caps.is_valid(&json!({"join_requests.preview":flag})));
    }
    for flag in [Value::Null, json!({}), json!({"enabled":true}), json!(1), json!("true")] {
        assert!(!caps.is_valid(&json!({"join_requests.preview":flag})));
    }
    // Frozen list/answer remain open and retain their original fields/results.
    let list = schemas.validator("methods/groups.json#/$defs/join_requests.list.params");
    assert!(list.is_valid(&json!({"account_id":"a","chat_id":"group","limit":1,"future":true})));
    let answer = schemas.validator("methods/groups.json#/$defs/join_requests.answer.params");
    assert!(answer.is_valid(&json!({"account_id":"a","chat_id":"group","user_id":"42","approve":true,"future":true})));
    let answer_result = schemas.validator("methods/groups.json#/$defs/join_requests.answer.result");
    assert!(answer_result.is_valid(&json!({})));
}

#[test]
fn group_photo_foundation_schemas_are_closed_and_do_not_inherit_generic_flags() {
    let schemas = Schemas::load();
    let source = json!({"size":1,"sha256":"a".repeat(64),"format":"png_rgb8_square_v1","width":160,"height":160});
    let preview = json!({"context":"b".repeat(32),"title":"Synthetic group","kind":"supergroup","current":"absent","operation":"set","source":source});
    let result = json!({"path":"/synthetic/stage/bytes","source":source,"review_context":null,"bytes_base64":null,"remaining_ms":600000});
    for (definition,value) in [
        ("GroupPhotoSource",source),
        ("group.preview_photo.params",json!({"account_id":"a","chat_id":"group","path":"/synthetic/stage/bytes"})),
        ("group.preview_photo.result",preview.clone()),
        ("sources.group_photo.params",json!({"account_id":"a","parent_request_id":1})),
        ("sources.group_photo.result",result.clone()),
    ] {
        let validator=schemas.validator(&format!("methods/groups.json#/$defs/{definition}"));
        assert!(validator.is_valid(&value),"{definition}");
        for field in value.as_object().unwrap().keys() {
            let mut missing=value.clone();missing.as_object_mut().unwrap().remove(field);
            assert!(!validator.is_valid(&missing),"{definition}: missing {field}");
        }
        let mut extra=value;extra["extra"]=Value::Null;assert!(!validator.is_valid(&extra));
    }
    let p=schemas.validator("methods/groups.json#/$defs/group.preview_photo.result");
    let mut incoherent=preview;incoherent["current"]=json!("present");assert!(!p.is_valid(&incoherent));
    let s=schemas.validator("methods/groups.json#/$defs/sources.group_photo.result");
    let mut mismatch=result;mismatch["review_context"]=json!("b".repeat(32));assert!(!s.is_valid(&mismatch));
    mismatch["bytes_base64"]=json!("YQ==");assert!(s.is_valid(&mismatch));
    let caps=schemas.validator("capabilities.json#/$defs/Capabilities");
    let good=json!({"source":"host_bytes_v1","image":"png_rgb8_square_v1","max_bytes":1048576});
    assert!(caps.is_valid(&json!({"group.photo.upload":good})));
    assert!(caps.is_valid(&json!({"group.photo.upload":false})));
    for bad in [Value::Null,json!(true),json!(1),json!("true"),json!({}),
        json!({"source":"host_bytes_v1","image":"png_rgb8_square_v1","max_bytes":1048576,"extra":false}),
        json!({"source":"path_v1","image":"png_rgb8_square_v1","max_bytes":1048576}),
        json!({"source":"host_bytes_v1","image":"png_rgb8_square_v1","max_bytes":1048577})] {
        assert!(!caps.is_valid(&json!({"group.photo.upload":bad})),"known property cannot fall back to generic Flag");
    }
    let detail=schemas.validator("errors.json#/$defs/GroupPhotoUploadDetail");
    let good=json!({"version":1,"phase":"before_remote","final_dispatched":false,"retry_safe":false});
    assert!(detail.is_valid(&good));
    for field in ["version","phase","final_dispatched","retry_safe"] {
        let mut bad=good.clone();bad.as_object_mut().unwrap().remove(field);assert!(!detail.is_valid(&bad));
    }
    let mut extra=good;extra["proof"]=json!(true);assert!(!detail.is_valid(&extra));
}

#[test]
fn group_creation_preview_schema_has_closed_required_nulls_and_boolean_capability() {
    let schemas = Schemas::load();
    let params = schemas.validator("methods/groups.json#/$defs/group.preview_create.params");
    let result = schemas.validator("methods/groups.json#/$defs/group.preview_create.result");
    let detail = schemas.validator("errors.json#/$defs/GroupCreateDetail");
    let good_params = json!({"account_id":"synthetic","title":"Study","user_id":"42"});
    let good_result = json!({"title":"Study","user_id":"42","user_label":null,"kind":null,"auto_delete_seconds":null,"can_create":false});
    let good_detail =
        json!({"version":1,"outcome":"not_created","basis":"not_dispatched","retry_safe":false});
    for (validator, value) in [
        (&params, good_params),
        (&result, good_result.clone()),
        (&detail, good_detail),
    ] {
        assert!(validator.is_valid(&value));
        for field in value.as_object().unwrap().keys() {
            let mut missing = value.clone();
            missing.as_object_mut().unwrap().remove(field);
            assert!(!validator.is_valid(&missing));
        }
        let mut extra = value;
        extra["extra"] = Value::Null;
        assert!(!validator.is_valid(&extra));
    }
    let mut incoherent = good_result.clone();
    incoherent["can_create"] = json!(true);
    assert!(!result.is_valid(&incoherent));
    for (field, bad) in [
        ("kind", json!("channel")),
        ("kind", json!("group")),
        ("auto_delete_seconds", json!(-1)),
        ("auto_delete_seconds", json!(2147483648_i64)),
        ("auto_delete_seconds", json!(true)),
        ("can_create", json!(1)),
    ] {
        let mut bad_result = good_result.clone();
        bad_result[field] = bad;
        assert!(!result.is_valid(&bad_result));
    }
    let caps = schemas.validator("capabilities.json#/$defs/Capabilities");
    assert!(caps.is_valid(&json!({"group.create.preview":true})));
    assert!(caps.is_valid(&json!({"group.create.preview":false})));
    for bad in [Value::Null, json!(1), json!({}), json!({"enabled":true})] {
        assert!(!caps.is_valid(&json!({"group.create.preview":bad})));
    }
    // The Native four-key subset does not narrow the platform-neutral frozen schema.
    let old = schemas.validator("methods/groups.json#/$defs/group.create.params");
    assert!(old.is_valid(&json!({"account_id":"a","title":"Study","user_ids":[],"kind":null,"about":null,"extra":true})));
}

#[test]
fn group_join_preview_schema_required_nulls_matrix_and_literal_boolean() {
    let schemas = Schemas::load();
    let p=schemas.validator("methods/groups.json#/$defs/group.preview_join_by_link.params");
    let r=schemas.validator("methods/groups.json#/$defs/group.preview_join_by_link.result");
    let d=schemas.validator("errors.json#/$defs/GroupJoinDetail");
    let good=json!({"account_id":"synthetic","link":"https://t.me/+Synthetic_42-"});assert!(p.is_valid(&good));
    for link in ["https://t.me/+A\n","https://t.me/+A?x","https://t.me/+","https://t.me/+%41"," https://t.me/+A"] {let mut bad=good.clone();bad["link"]=json!(link);assert!(!p.is_valid(&bad));}
    let concrete=json!({"chat_id":"-1000000000042","title":"Synthetic","about":"","kind":"supergroup","state":"eligible","can_join":true});assert!(r.is_valid(&concrete));
    let mut already=concrete.clone();already["state"]=json!("already_member");already["can_join"]=json!(false);assert!(r.is_valid(&already));
    let unavailable=json!({"chat_id":null,"title":null,"about":null,"kind":null,"state":"unavailable","can_join":false});assert!(r.is_valid(&unavailable));
    for title in [Value::Null,json!("Observed"),json!("")] {for about in [Value::Null,json!("Observed"),json!("")] {let mut v=unavailable.clone();v["title"]=title.clone();v["about"]=about;assert!(r.is_valid(&v));}}
    for value in [concrete.clone(),unavailable.clone()] {for key in ["chat_id","title","about","kind","state","can_join"] {let mut bad=value.clone();bad.as_object_mut().unwrap().remove(key);assert!(!r.is_valid(&bad));}let mut bad=value;bad["extra"]=Value::Null;assert!(!r.is_valid(&bad));}
    for (key,bad) in [("chat_id",Value::Null),("chat_id",json!("-1000000000000")),("chat_id",json!("-9223373036854775808")),("title",json!(" ")),("title",json!("a\n")),("about",Value::Null),("about",json!("\u{202e}")),("can_join",json!(false)),("state",json!("alreadyMember"))] {let mut v=concrete.clone();v[key]=bad;assert!(!r.is_valid(&v),"{key}");}
    let detail=json!({"version":1,"outcome":"not_performed","basis":"not_dispatched","retry_safe":false});assert!(d.is_valid(&detail));let mut extra=detail;extra["proof"]=json!(true);assert!(!d.is_valid(&extra));
    let caps=schemas.validator("capabilities.json#/$defs/Capabilities");for value in [json!(true),json!(false)] {assert!(caps.is_valid(&json!({"group.join_by_link.preview":value})));}for value in [Value::Null,json!(1),json!("true"),json!([]),json!({})] {assert!(!caps.is_valid(&json!({"group.join_by_link.preview":value})));}
}
