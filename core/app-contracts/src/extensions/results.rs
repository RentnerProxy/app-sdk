use serde_json::{Map, Value};

use super::UiExtensionError;
use crate::validation::protocol_order;

// Match the native host's app UI schema expansion limits.
const MAX_ENTRIES: usize = 100;
const MAX_REFERENCE_BYTES: usize = 1024;
const MAX_SCHEMA_NODES: usize = 192;
const MAX_SCHEMA_DEPTH: usize = 20;
const MAX_SCHEMA_BYTES: usize = 32 * 1024;
const MAX_SCHEMA_PATTERNS: usize = 8;
const MAX_PATTERN_BYTES: usize = 1024;

pub(super) fn check(manifest: &Value, document: &Value) -> Result<(), UiExtensionError> {
    let Some(paths) = document["paths"].as_object() else {
        return Ok(());
    };
    for (path, methods) in paths {
        let Some(id) = path.strip_prefix("/app/v1/api/").filter(|id| valid_id(id)) else {
            continue;
        };
        let post = &methods["post"];
        let Some(results) = post["x-rentnerproxy-access"].get("results") else {
            continue;
        };
        let operation = format!("/paths/~1app~1v1~1api~1{id}/post");
        let access = |code, message| {
            UiExtensionError::new(
                format!("{operation}/x-rentnerproxy-access/results"),
                code,
                message,
            )
        };
        let field = |key| results[key].as_str().filter(|name| valid_field(name));
        let (Some(list_field), Some(id_field)) = (field("listField"), field("resourceIdField"))
        else {
            return Err(access(
                "invalidResults",
                "Invalid x-rentnerproxy-access.results",
            ));
        };
        let minimum = manifest["requires"]["platformApi"]
            .as_str()
            .and_then(|range| range.strip_prefix(">=")?.split_once(" <"))
            .and_then(|(minimum, _)| protocol_order(minimum));
        if !minimum
            .zip(protocol_order("1.1.0"))
            .is_some_and(|(minimum, floor)| minimum >= floor)
        {
            return Err(access(
                "platformApiTooOld",
                "Results require a platformApi minimum of 1.1.0 or newer",
            ));
        }
        let response = content_schema(document, &post["responses"]["200"]);
        if !response
            .is_some_and(|schema| filterable_response(document, schema, list_field, id_field))
        {
            return Err(UiExtensionError::new(
                format!("{operation}/responses/200"),
                "unfilterableResults",
                "Results require a filterable 200 application/json response schema",
            ));
        }
    }
    Ok(())
}

fn valid_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    let alphanumeric = |byte: &u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
    bytes.len() <= 64
        && bytes.first().is_some_and(alphanumeric)
        && bytes
            .iter()
            .all(|byte| alphanumeric(byte) || matches!(byte, b'_' | b'-'))
}

/// A filterable response is an object that holds only the list and an optional cursor, where the
/// list items are objects that require the resource ID as a string.
fn filterable_response(document: &Value, schema: &Value, list_field: &str, id_field: &str) -> bool {
    let mut budget = Expansion {
        nodes: MAX_SCHEMA_NODES,
        bytes: MAX_SCHEMA_BYTES,
        patterns: MAX_SCHEMA_PATTERNS,
    };
    let Some(schema) = expand_schema(document, schema, &mut budget, 0) else {
        return false;
    };
    let composed = |schema: &Value| {
        ["allOf", "anyOf", "oneOf"]
            .iter()
            .any(|k| schema.get(k).is_some())
    };
    let Some(properties) = schema["properties"].as_object() else {
        return false;
    };
    if schema["type"] != "object"
        || composed(&schema)
        || schema["additionalProperties"] != false
        || properties
            .keys()
            .any(|key| *key != list_field && key != "nextCursor")
    {
        return false;
    }
    if let Some(cursor) = properties.get("nextCursor") {
        let nullable = cursor["type"] == json_array(["string", "null"])
            || cursor["type"] == json_array(["null", "string"]);
        if composed(cursor) || !(cursor["type"] == "string" || nullable) {
            return false;
        }
    }
    let Some(list) = properties.get(list_field) else {
        return false;
    };
    let item = &list["items"];
    list["type"] == "array"
        && !composed(list)
        && item["type"] == "object"
        && !composed(item)
        && item["required"]
            .as_array()
            .is_some_and(|required| required.iter().any(|name| name.as_str() == Some(id_field)))
        && item["properties"][id_field]["type"] == "string"
}

fn json_array<const N: usize>(values: [&str; N]) -> Value {
    Value::Array(
        values
            .iter()
            .map(|value| Value::String((*value).into()))
            .collect(),
    )
}

fn content_schema<'a>(document: &'a Value, mut object: &'a Value) -> Option<&'a Value> {
    for _ in 0..=MAX_SCHEMA_DEPTH {
        let Some(reference) = object.get("$ref") else {
            return object["content"]["application/json"].get("schema");
        };
        object = document.pointer(&local_pointer(reference.as_str()?)?)?;
    }
    None
}

fn local_pointer(reference: &str) -> Option<String> {
    let fragment = reference.strip_prefix('#')?;
    if fragment.len() > MAX_REFERENCE_BYTES || fragment.contains('#') {
        return None;
    }
    let mut bytes = fragment.bytes();
    let mut pointer = Vec::with_capacity(fragment.len());
    while let Some(byte) = bytes.next() {
        pointer.push(if byte == b'%' {
            let high = char::from(bytes.next()?).to_digit(16)?;
            let low = char::from(bytes.next()?).to_digit(16)?;
            (high * 16 + low) as u8
        } else {
            byte
        });
    }
    let pointer = String::from_utf8(pointer).ok()?;
    if !pointer.starts_with('/')
        || pointer.as_bytes().iter().enumerate().any(|(index, byte)| {
            *byte == b'~' && !matches!(pointer.as_bytes().get(index + 1), Some(b'0' | b'1'))
        })
    {
        return None;
    }
    Some(pointer)
}

fn valid_field(field: &str) -> bool {
    let bytes = field.as_bytes();
    bytes.len() <= 64
        && bytes.first().is_some_and(u8::is_ascii_alphabetic)
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
}
struct Expansion {
    nodes: usize,
    bytes: usize,
    patterns: usize,
}

impl Expansion {
    fn charge(&mut self, bytes: usize) -> Option<()> {
        self.bytes = self.bytes.checked_sub(bytes)?;
        Some(())
    }

    fn literal(&mut self, value: &Value) -> Option<()> {
        self.charge(16)?;
        match value {
            Value::String(text) => self.charge(text.len())?,
            Value::Array(items) => {
                for item in items {
                    self.literal(item)?;
                }
            }
            Value::Object(fields) => {
                for (name, field) in fields {
                    self.charge(name.len())?;
                    self.literal(field)?;
                }
            }
            _ => {}
        }
        Some(())
    }
}

fn expand_schema(
    document: &Value,
    schema: &Value,
    budget: &mut Expansion,
    depth: usize,
) -> Option<Value> {
    if depth > MAX_SCHEMA_DEPTH {
        return None;
    }
    budget.nodes = budget.nodes.checked_sub(1)?;
    budget.charge(16)?;
    if schema.is_boolean() {
        return Some(schema.clone());
    }
    let fields = schema.as_object()?;
    if let Some(reference) = fields.get("$ref") {
        let pointer = reference.as_str()?.strip_prefix('#')?;
        let name = pointer.strip_prefix("/components/schemas/")?;
        if fields.len() != 1 || name.is_empty() || name.contains(['/', '%']) {
            return None;
        }
        return expand_schema(document, document.pointer(pointer)?, budget, depth + 1);
    }
    let mut expanded = Map::new();
    for (key, value) in fields {
        budget.charge(key.len())?;
        let value = match key.as_str() {
            "properties" => {
                let fields = value.as_object()?;
                let mut properties = Map::new();
                for (name, child) in fields {
                    budget.charge(name.len())?;
                    let child = expand_schema(document, child, budget, depth + 1)?;
                    properties.insert(name.clone(), child);
                }
                Value::Object(properties)
            }
            "items" | "additionalProperties" => expand_schema(document, value, budget, depth + 1)?,
            "allOf" | "anyOf" | "oneOf" | "prefixItems" => {
                let children = value
                    .as_array()?
                    .iter()
                    .map(|child| expand_schema(document, child, budget, depth + 1))
                    .collect::<Option<Vec<_>>>()?;
                Value::Array(children)
            }
            "type" | "const" | "minimum" | "maximum" | "exclusiveMinimum" | "exclusiveMaximum"
            | "multipleOf" | "minLength" | "maxLength" | "minItems" | "maxItems"
            | "minProperties" | "maxProperties" => {
                budget.literal(value)?;
                value.clone()
            }
            "pattern" if value.as_str()?.len() <= MAX_PATTERN_BYTES => {
                budget.patterns = budget.patterns.checked_sub(1)?;
                budget.literal(value)?;
                value.clone()
            }
            "enum" | "required" if value.as_array()?.len() <= MAX_ENTRIES => {
                budget.literal(value)?;
                value.clone()
            }
            "title" | "description" | "default" | "examples" | "example" | "deprecated" => {
                continue;
            }
            _ => return None,
        };
        expanded.insert(key.clone(), value);
    }
    Some(Value::Object(expanded))
}
