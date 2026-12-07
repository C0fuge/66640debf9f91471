//! Bounded shape-only Lottie JSON boundary shared with the reaction viewer.
//! Telegram owns gzip decoding; this layer independently checks the complete
//! JSON before a purpose session can expose bytes. Never accepts SVG, scripts,
//! images, fonts, external assets or renderer-selected paths.
use super::format::Format;
use crate::wire::{Failure, Result};
use serde_json::Value;
const MAX_BYTES: usize = 2 * 1024 * 1024;
fn unsupported<T>() -> Result<T> {
    Err(Failure::Unsupported)
}
fn number(value: Option<&Value>) -> Result<f64> {
    value
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite() && v.abs() <= 1_000_000.)
        .ok_or(Failure::Unsupported)
}
fn empty(value: Option<&Value>) -> bool {
    value.is_none_or(|v| v.as_array().is_some_and(Vec::is_empty))
}
fn zero(value: Option<&Value>) -> bool {
    value.is_none_or(|v| v.as_i64() == Some(0))
}
struct Budget {
    nodes: usize,
    points: usize,
    shapes: usize,
}
impl Budget {
    fn walk(&mut self, value: &Value, depth: usize) -> Result<()> {
        self.nodes += 1;
        if self.nodes > 100_000 || depth > 32 {
            return unsupported();
        }
        match value {
            Value::Number(_) => {
                number(Some(value))?;
            }
            Value::String(s) => {
                if s.len() > 256 {
                    return unsupported();
                }
            }
            Value::Array(values) => {
                if values.len() > 4096 {
                    return unsupported();
                }
                for value in values {
                    self.walk(value, depth + 1)?;
                }
            }
            Value::Object(object) => {
                if object.len() > 64 {
                    return unsupported();
                }
                for (key, value) in object {
                    if key.len() > 64
                        || matches!(
                            key.as_str(),
                            "refId"
                                | "expression"
                                | "exp"
                                | "ef"
                                | "tm"
                                | "sk"
                                | "sa"
                                | "to"
                                | "ti"
                        )
                        || key == "x" && value.is_string()
                    {
                        return unsupported();
                    }
                    if matches!(key.as_str(), "v" | "i" | "o") && value.is_array() {
                        // Path vertex/control-point arrays; keyframe easing arrays
                        // are tiny and counting them too keeps the bound conservative.
                        self.points += value.as_array().unwrap().len();
                        if self.points > 12288 {
                            return unsupported();
                        }
                    }
                    self.walk(value, depth + 1)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    fn shapes(&mut self, values: &Value, depth: usize) -> Result<()> {
        if depth > 8 {
            return unsupported();
        }
        let values = values.as_array().ok_or(Failure::Unsupported)?;
        for shape in values {
            self.shapes += 1;
            if self.shapes > 512 {
                return unsupported();
            }
            let object = shape.as_object().ok_or(Failure::Unsupported)?;
            if !zero(object.get("bm")) || object.get("hd").is_some_and(|v| v.as_bool().is_none()) {
                return unsupported();
            }
            match object.get("ty").and_then(Value::as_str) {
                Some("gr") => {
                    self.shapes(object.get("it").ok_or(Failure::Unsupported)?, depth + 1)?
                }
                Some("st") if object.contains_key("d") => return unsupported(),
                Some("sh" | "fl" | "st" | "el" | "rc" | "tr") => {}
                _ => return unsupported(),
            }
        }
        Ok(())
    }
}
pub(super) fn recognize(bytes: &[u8]) -> Result<Format> {
    if bytes.is_empty() || bytes.len() > MAX_BYTES {
        return unsupported();
    }
    let value: Value = serde_json::from_slice(bytes).map_err(|_| Failure::Unsupported)?;
    let root = value.as_object().ok_or(Failure::Unsupported)?;
    let mut budget = Budget {
        nodes: 0,
        points: 0,
        shapes: 0,
    };
    budget.walk(&value, 0)?;
    let (width, height, fr, ip, op) = (
        number(root.get("w"))?,
        number(root.get("h"))?,
        number(root.get("fr"))?,
        number(root.get("ip"))?,
        number(root.get("op"))?,
    );
    if !(1. ..=512.).contains(&width)
        || !(1. ..=512.).contains(&height)
        || !(1. ..=60.).contains(&fr)
        || ip < 0.
        || op <= ip
        || op - ip > 180.
        || !zero(root.get("ddd"))
        || !empty(root.get("assets"))
        || !empty(root.get("chars"))
        || root.contains_key("fonts")
    {
        return unsupported();
    }
    let layers = root
        .get("layers")
        .and_then(Value::as_array)
        .ok_or(Failure::Unsupported)?;
    if layers.is_empty() || layers.len() > 32 {
        return unsupported();
    }
    for layer in layers {
        let layer = layer.as_object().ok_or(Failure::Unsupported)?;
        if layer.get("ty").and_then(Value::as_i64) != Some(4)
            || !zero(layer.get("ddd"))
            || !zero(layer.get("bm"))
            || !zero(layer.get("tt"))
            || !zero(layer.get("td"))
            || !zero(layer.get("ao"))
            || layer.contains_key("parent")
            || !empty(layer.get("masksProperties"))
            || !layer.get("ks").is_some_and(Value::is_object)
            || layer.get("sr").is_some_and(|v| v.as_f64() != Some(1.))
        {
            return unsupported();
        }
        budget.shapes(layer.get("shapes").ok_or(Failure::Unsupported)?, 0)?;
    }
    Ok(Format {
        kind: "animation",
        mime: "application/vnd.contact-hub.reaction+json",
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Value {
        serde_json::json!({"v":"5.7.4","w":512,"h":512,"fr":60,"ip":0,"op":180,"assets":[],"layers":[{"ty":4,"ks":{},"shapes":[{"ty":"el","p":{"a":0,"k":[256,256]},"s":{"a":0,"k":[64,64]}},{"ty":"fl","c":{"a":0,"k":[1,0,0,1]}}]}]})
    }
    fn accepts(value: &Value) -> bool {
        recognize(&serde_json::to_vec(value).unwrap()).is_ok()
    }
    #[test]
    fn bounded_shape_json_only() {
        let mut v = fixture();
        assert!(accepts(&v));
        v["assets"] = serde_json::json!([{"p":"https://invalid/image.png"}]);
        assert!(!accepts(&v));
        v = fixture();
        v["layers"][0]["shapes"][0]["ty"] = Value::from("image");
        assert!(!accepts(&v));
        v = fixture();
        v["layers"][0]["ks"]["p"] = serde_json::json!({"x":"unsafe expression"});
        assert!(!accepts(&v));
        v = fixture();
        v["op"] = Value::from(181);
        assert!(!accepts(&v));
        v = fixture();
        v["w"] = Value::from(513);
        assert!(!accepts(&v));
        v = fixture();
        v["layers"][0]["parent"] = Value::from(1);
        assert!(!accepts(&v));
        assert!(recognize(b"\x1f\x8braw gzip").is_err());
    }
}
