//! Bounded, local vector animation for the expression-free canvas player.
use super::{Failure, Result, format::Format};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub(super) const LIMIT: usize = 512 * 1024;

fn children(value: &Value, nodes: &mut usize, depth: u8) -> Option<()> {
    *nodes = nodes.checked_sub(1)?;
    if depth > 32 {
        return None;
    }
    match value {
        Value::Array(values) => {
            if values.len() > 4096 {
                return None;
            }
            for value in values {
                children(value, nodes, depth + 1)?;
            }
        }
        Value::Object(values) => {
            if values.keys().any(|key| {
                matches!(
                    key.as_str(),
                    "__proto__"
                        | "constructor"
                        | "prototype"
                        | "segments"
                        | "fonts"
                        | "chars"
                        | "ef"
                        | "expression"
                        | "script"
                )
            }) || values
                .get("ty")
                .and_then(Value::as_str)
                .is_some_and(|kind| {
                    !matches!(
                        kind,
                        "gr" | "tr"
                            | "sh"
                            | "el"
                            | "rc"
                            | "sr"
                            | "fl"
                            | "st"
                            | "gf"
                            | "gs"
                            | "tm"
                            | "rd"
                    )
                })
                || values.get("x").is_some_and(Value::is_string)
            {
                return None;
            }
            for value in values.values() {
                children(value, nodes, depth + 1)?;
            }
        }
        Value::Number(number) => {
            if number.as_f64()?.abs() > 1_000_000.0 {
                return None;
            }
        }
        Value::String(value) if value.len() > 512 => return None,
        _ => {}
    }
    Some(())
}

fn layers<'a>(
    value: &'a Value,
    assets: &BTreeMap<&str, &'a Value>,
    remaining: &mut usize,
    depth: u8,
) -> Option<()> {
    let list = value.as_array()?;
    if depth > 8 || list.len() > 128 {
        return None;
    }
    let mut parents = BTreeMap::new();
    for layer in list {
        *remaining = remaining.checked_sub(1)?;
        let ty = layer.get("ty")?.as_u64()?;
        if !matches!(ty, 0 | 1 | 3 | 4)
            || layer
                .get("ddd")
                .is_some_and(|value| value.as_u64() != Some(0))
        {
            return None;
        }
        for dimension in ["w", "h", "sw", "sh"] {
            if layer
                .get(dimension)
                .is_some_and(|value| !value.as_u64().is_some_and(|n| (1..=512).contains(&n)))
            {
                return None;
            }
        }
        if let Some(index) = layer.get("ind").and_then(Value::as_i64)
            && parents
                .insert(index, layer.get("parent").and_then(Value::as_i64))
                .is_some()
        {
            return None;
        }
        if ty == 0 {
            layers(
                assets.get(layer.get("refId")?.as_str()?)?,
                assets,
                remaining,
                depth + 1,
            )?;
        }
    }
    for &index in parents.keys() {
        let mut current = Some(index);
        let mut seen = BTreeSet::new();
        while let Some(index) = current {
            if !seen.insert(index) {
                return None;
            }
            current = *parents.get(&index)?;
        }
    }
    Some(())
}

fn validate(bytes: &[u8]) -> Option<()> {
    if bytes.len() > LIMIT {
        return None;
    }
    let value = serde_json::from_slice::<Value>(bytes).ok()?;
    for dimension in ["w", "h"] {
        if !(1..=512).contains(&value.get(dimension)?.as_u64()?) {
            return None;
        }
    }
    let rate = value.get("fr")?.as_f64()?;
    let start = value.get("ip")?.as_f64()?;
    let frames = value.get("op")?.as_f64()? - start;
    if !(1.0..=60.0).contains(&rate)
        || !(-180.0..=180.0).contains(&start)
        || frames <= 0.0
        || frames > rate * 3.0 + 1.0
    {
        return None;
    }
    let mut assets = BTreeMap::new();
    if let Some(value) = value.get("assets") {
        let entries = value.as_array()?;
        if entries.len() > 64 {
            return None;
        }
        for item in entries {
            let item = item.as_object()?;
            if !item
                .keys()
                .all(|key| matches!(key.as_str(), "id" | "nm" | "fr" | "w" | "h" | "layers"))
            {
                return None;
            }
            let id = item.get("id")?.as_str()?;
            if assets.insert(id, item.get("layers")?).is_some() {
                return None;
            }
        }
    }
    children(&value, &mut 80_000, 0)?;
    layers(value.get("layers")?, &assets, &mut 384, 0)
}

pub(super) fn recognize(bytes: &[u8]) -> Result<Format> {
    validate(bytes).ok_or(Failure::Unsupported)?;
    Ok(Format {
        kind: "animation",
        mime: "application/vnd.contact-hub.emoji+json",
    })
}
