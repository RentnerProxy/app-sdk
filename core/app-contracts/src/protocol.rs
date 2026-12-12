use std::collections::{HashMap, HashSet, hash_map::Entry};

use jsonschema::{ValidationError, Validator, error::ValidationErrorKind};
use serde_json::{Number, Value};

use crate::extensions::{EXTENSIONS, UiExtensionError};
use crate::validation::{array, string, unique_strings};
use crate::{ContractError, MAX_JSON_DEPTH, compile_schema, embedded_schema, validate_shape};

const DOCUMENTS: &str = "x-rentnerproxy-protocol-documents";
const MAX_JSON_NUMBER: f64 = 9_007_199_254_740_991.0;
/// Serialized size limit of a legacy handoff part.
const MAX_PART_BYTES: usize = 262_144;
/// Serialized size limit of the detail of a remote UI event.
const MAX_EVENT_DETAIL_BYTES: usize = 65_536;

/// Whether incident text holds a run a mail client could turn into a link: a URL scheme
/// (`letter [letters, digits, + . -]* ://`), `www.` or `mailto:`, ignoring case.
fn link_like(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if lower.contains("www.") || lower.contains("mailto:") {
        return true;
    }
    lower.match_indices("://").any(|(index, _)| {
        lower[..index]
            .chars()
            .rev()
            .take_while(|character| {
                character.is_ascii_alphanumeric() || matches!(character, '+' | '.' | '-')
            })
            .any(|character| character.is_ascii_alphabetic())
    })
}

/// Unique entry IDs, the limit of each extension target, and cell actions that name a declared
/// row action. The JSON Schema bounds the document itself.
fn consistent_extensions(entries: &[Value]) -> Result<(), UiExtensionError> {
    let actions: HashSet<&str> = entries
        .iter()
        .filter(|entry| entry["target"] == "proxyHosts.table.rowAction")
        .map(|entry| string(&entry["id"]))
        .collect();
    let mut ids = HashSet::new();
    let mut counts = HashMap::new();
    for (index, entry) in entries.iter().enumerate() {
        let error = |field, code, message| {
            UiExtensionError::new(
                format!("/{EXTENSIONS}/extensions/{index}/{field}"),
                code,
                message,
            )
        };
        if !ids.insert(string(&entry["id"])) {
            return Err(error("id", "duplicateId", "Extension IDs must be unique"));
        }
        let target = string(&entry["target"]);
        let (limit, message) = match target {
            "app.page" => (8, "At most 8 app pages are allowed"),
            "proxyHosts.table.column" => (2, "At most 2 proxy host table columns are allowed"),
            "proxyHosts.table.rowAction" => (4, "At most 4 proxy host row actions are allowed"),
            _ => unreachable!("validated extension target"),
        };
        let count = counts.entry(target).or_insert(0);
        *count += 1;
        if *count > limit {
            return Err(error("target", "targetLimit", message));
        }
        if target == "proxyHosts.table.column"
            && entry
                .get("action")
                .is_some_and(|action| !actions.contains(string(action)))
        {
            return Err(error(
                "action",
                "undeclaredAction",
                "Column action must name a declared row action",
            ));
        }
    }
    Ok(())
}

/// UTF-8 length of the ECMAScript `JSON.stringify` form of decoded wire JSON.
pub(crate) fn json_text_len(value: &Value) -> usize {
    match value {
        Value::Null | Value::Bool(true) => 4,
        Value::Bool(false) => 5,
        Value::Number(number) => number_text_len(number),
        Value::String(text) => string_text_len(text),
        Value::Array(items) => {
            items.iter().map(json_text_len).sum::<usize>() + items.len().max(1) + 1
        }
        Value::Object(fields) => {
            let members = fields
                .iter()
                .map(|(key, value)| string_text_len(key) + 1 + json_text_len(value));
            members.sum::<usize>() + fields.len().max(1) + 1
        }
    }
}

fn string_text_len(text: &str) -> usize {
    let mut length = 2;
    for character in text.chars() {
        length += match character {
            '"' | '\\' | '\u{8}' | '\u{c}' | '\n' | '\r' | '\t' => 2,
            _ if character < ' ' => 6,
            _ => character.len_utf8(),
        };
    }
    length
}

/// ECMAScript `Number::toString` length for a number within the wire bound.
fn number_text_len(number: &Number) -> usize {
    let value = number.as_f64().unwrap_or_default();
    if value.fract() == 0.0 {
        return (value as i64).to_string().len();
    }
    let scientific = format!("{:e}", value.abs());
    let Some((mantissa, exponent)) = scientific.split_once('e') else {
        return scientific.len();
    };
    let digits = mantissa.len() - usize::from(mantissa.contains('.'));
    let point = exponent.parse::<i32>().unwrap_or_default() + 1;
    let length = match point {
        1..=21 => digits + 1,
        -5..=0 => digits + 2 + point.unsigned_abs() as usize,
        _ => {
            let exponent_digits = (point - 1).unsigned_abs().to_string().len();
            digits + usize::from(digits > 1) + 2 + exponent_digits
        }
    };
    length + usize::from(value < 0.0)
}

fn is_wire_json(value: &Value, depth: usize) -> bool {
    match value {
        Value::Number(number) => number
            .as_f64()
            .is_some_and(|value| value.abs() <= MAX_JSON_NUMBER),
        Value::Array(items) => {
            depth < MAX_JSON_DEPTH && items.iter().all(|item| is_wire_json(item, depth + 1))
        }
        Value::Object(fields) => {
            depth < MAX_JSON_DEPTH && fields.values().all(|value| is_wire_json(value, depth + 1))
        }
        _ => true,
    }
}

fn pointer_member(parent: &str, member: &str) -> String {
    format!("{parent}/{}", member.replace('~', "~0").replace('/', "~1"))
}

fn extension_shape_error(
    error: &ValidationError<'_>,
    root: &str,
    declaration: bool,
) -> UiExtensionError {
    use ValidationErrorKind as Kind;

    let path = error.instance_path().as_str();
    let location = format!("{root}{path}");
    let (pointer, code, message) = match error.kind() {
        Kind::OneOfNotValid { context } if declaration && error.instance().is_object() => {
            let target = format!("{path}/target");
            if error
                .instance()
                .get("target")
                .and_then(Value::as_str)
                .is_some()
                && let Some(issue) = context
                    .iter()
                    .find(|issues| {
                        !issues.iter().any(|issue| {
                            issue.instance_path().as_str() == target
                                && matches!(issue.kind(), Kind::Constant { .. })
                        })
                    })
                    .and_then(|issues| issues.first())
            {
                return extension_shape_error(issue, root, declaration);
            }
            (
                format!("{location}/target"),
                "invalidTarget",
                "Expected a supported extension target",
            )
        }
        Kind::AnyOf { context } => {
            if let Some(issue) = context
                .iter()
                .find(|issues| {
                    !issues.iter().any(|issue| {
                        issue.instance_path().as_str() == path
                            && matches!(issue.kind(), Kind::Type { .. })
                    })
                })
                .and_then(|issues| issues.first())
            {
                return extension_shape_error(issue, root, declaration);
            }
            let message = if declaration {
                "Expected a label or a translation object"
            } else {
                "Value has the wrong JSON type for the access declaration"
            };
            (location, "invalidType", message)
        }
        Kind::Required { property } => (
            pointer_member(&location, string(property)),
            "missingField",
            "Required field is missing",
        ),
        Kind::Constant { .. } if declaration && path == "/version" => (
            location,
            "unsupportedVersion",
            "Expected extension catalog version 1.0.0",
        ),
        Kind::AdditionalProperties { unexpected } => (
            unexpected.first().map_or_else(
                || location.clone(),
                |member| pointer_member(&location, member),
            ),
            "unexpectedField",
            "Field is unsupported",
        ),
        Kind::Constant { .. } | Kind::Enum { .. } => {
            (location, "invalidValue", "Expected a supported value")
        }
        Kind::MaxItems { .. } if declaration => {
            (location, "entryLimit", "Too many extension entries")
        }
        Kind::Pattern { .. } => (
            location,
            "invalidFormat",
            "Value does not match the required format",
        ),
        Kind::Type { .. } => (location, "invalidType", "Value has the wrong JSON type"),
        _ => (
            location,
            "invalidShape",
            "Value does not match the contract",
        ),
    };
    UiExtensionError::new(pointer, code, message)
}

/// Offline validators for the app protocol document registry. Callers enforce
/// input byte limits, reject duplicate JSON members during decoding, and verify
/// authorization, peer identity, and runtime paths.
pub struct ProtocolContracts {
    documents: HashMap<String, Validator>,
}

impl ProtocolContracts {
    /// Compile the embedded protocol validators once for reuse.
    pub fn new() -> Result<Self, ContractError> {
        Self::from_schema(embedded_schema()?)
    }

    fn from_schema(mut schema: Value) -> Result<Self, ContractError> {
        let registry = schema
            .as_object_mut()
            .and_then(|object| object.remove(DOCUMENTS))
            .ok_or(ContractError::InvalidSchema)?;
        let names = registry
            .as_array()
            .filter(|names| !names.is_empty())
            .ok_or(ContractError::InvalidSchema)?;
        let mut documents = HashMap::with_capacity(names.len());
        for name in names {
            let name = name.as_str().ok_or(ContractError::InvalidSchema)?;
            if !name.as_bytes().split_first().is_some_and(|(first, rest)| {
                first.is_ascii_uppercase() && rest.iter().all(u8::is_ascii_alphanumeric)
            }) || schema["$defs"].get(name).is_none()
            {
                return Err(ContractError::InvalidSchema);
            }
            let Entry::Vacant(entry) = documents.entry(name.to_owned()) else {
                return Err(ContractError::InvalidSchema);
            };
            entry.insert(compile_schema(&mut schema, name)?);
        }
        Ok(Self { documents })
    }

    /// Validate a document by its registered protocol schema name.
    pub fn validate(&self, name: &str, document: &Value) -> Result<(), ContractError> {
        if name == "UiExtensions" {
            return self
                .validate_extension_document(document)
                .map_err(|_| ContractError::InvalidShape);
        }
        let validator = self
            .documents
            .get(name)
            .ok_or(ContractError::InvalidShape)?;
        if !is_wire_json(document, 0) {
            return Err(ContractError::InvalidShape);
        }
        validate_shape(validator, document)?;
        if name == "BootstrapDescriptor" && document["appCredential"] == document["coreCredential"]
        {
            return Err(ContractError::InvalidShape);
        }
        if name == "AppReadiness"
            && !unique_strings(
                array(&document["providers"])
                    .iter()
                    .map(|provider| string(&provider["id"])),
            )
        {
            return Err(ContractError::InvalidShape);
        }
        if name == "AppIncidentChange"
            && document["status"] == "open"
            && (link_like(string(&document["title"])) || link_like(string(&document["message"])))
        {
            return Err(ContractError::InvalidShape);
        }
        if name == "DockerInventory" {
            let rows = array(&document["candidates"]);
            if !unique_strings(rows.iter().map(|row| string(&row["containerId"])))
                || rows
                    .iter()
                    .any(|row| !unique_strings(array(&row["domains"]).iter().map(string)))
            {
                return Err(ContractError::InvalidShape);
            }
        }
        if name == "UpstreamProbeBatch"
            && !unique_strings(
                array(&document["probes"])
                    .iter()
                    .map(|probe| string(&probe["hostId"])),
            )
        {
            return Err(ContractError::InvalidShape);
        }
        if name == "HostTableCellsRequest"
            && !unique_strings(array(&document["proxyHostIds"]).iter().map(string))
        {
            return Err(ContractError::InvalidShape);
        }
        if name == "HostTableCellsResult"
            && (!unique_strings(
                array(&document["cells"])
                    .iter()
                    .map(|cell| string(&cell["proxyHostId"])),
            ) || array(&document["cells"]).iter().any(|cell| {
                ["status", "text", "time", "measure"]
                    .iter()
                    .all(|member| cell.get(*member).is_none())
            }))
        {
            return Err(ContractError::InvalidShape);
        }
        if name == "LegacyHandoffPart" && json_text_len(&document["part"]) > MAX_PART_BYTES {
            return Err(ContractError::InvalidShape);
        }
        if name == "UiBridgeMessage"
            && document["type"] == "remote:event"
            && json_text_len(&document["detail"]) > MAX_EVENT_DETAIL_BYTES
        {
            return Err(ContractError::InvalidShape);
        }
        // Strictly ascending permission keys are unique and sorted.
        if name == "UiBridgeMessage"
            && document["type"] == "context"
            && document.get("permissionKeys").is_some_and(|keys| {
                !array(keys)
                    .windows(2)
                    .all(|pair| string(&pair[0]) < string(&pair[1]))
            })
        {
            return Err(ContractError::InvalidShape);
        }
        let problem = match name {
            "Problem" => Some(document),
            "Operation" if document["status"] == "failed" => Some(&document["problem"]),
            "ProviderResult"
                if document["profile"] == "dns"
                    && matches!(
                        document["payload"]["action"].as_str(),
                        Some("present" | "cleanup")
                    )
                    && document["payload"]["operation"]["status"] == "failed" =>
            {
                Some(&document["payload"]["operation"]["problem"])
            }
            "UiBridgeMessage"
                if document["type"] == "apiResult"
                    && document["result"]["ok"].as_bool() == Some(false) =>
            {
                Some(&document["result"]["problem"])
            }
            _ => None,
        };
        if let Some(problem) = problem
            && string(&problem["type"]).strip_prefix("urn:rentnerproxy:problem:")
                != Some(string(&problem["code"]))
        {
            return Err(ContractError::InvalidShape);
        }
        Ok(())
    }

    pub(crate) fn validate_extension_document(
        &self,
        document: &Value,
    ) -> Result<(), UiExtensionError> {
        self.validate_extension_schema("UiExtensions", document, &format!("/{EXTENSIONS}"))?;
        consistent_extensions(array(&document["extensions"]))
    }

    pub(crate) fn validate_extension_schema(
        &self,
        name: &str,
        document: &Value,
        root: &str,
    ) -> Result<(), UiExtensionError> {
        if !is_wire_json(document, 0) {
            return Err(UiExtensionError::new(
                root,
                "invalidJson",
                "JSON exceeds the contract's depth or number bounds",
            ));
        }
        let validator = self.documents.get(name).ok_or_else(|| {
            UiExtensionError::new(root, "invalidSchema", "Extension contract is unavailable")
        })?;
        validator
            .validate(document)
            .map_err(|error| extension_shape_error(&error, root, name == "UiExtensions"))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn measures_wire_json_like_json_stringify() {
        for (value, expected) in [
            (json!(0.5), 3),
            (json!(123.456), 7),
            (json!(0.000_001), 8),
            (json!(0.000_012_34), 10),
            (json!(1e-7), 4),
            (json!(1.5e-7), 6),
            (json!(1.5e-10), 7),
            (json!(-0.25), 5),
            (json!(3.0), 1),
            (json!(-0.0), 1),
            (json!(0.1 + 0.2), 19),
            (json!(9_007_199_254_740_991_u64), 16),
            (json!(-1234.5678), 10),
            (
                json!("\u{1}\u{1f}\u{7f}\"\\/\u{8}\u{c}\n\r\t\u{2028}\u{e4}\u{1f600}"),
                39,
            ),
            (json!([]), 2),
            (json!({}), 2),
            (json!([null, true, false]), 17),
            (json!({"a": [1, {"b": "c"}]}), 19),
        ] {
            assert_eq!(json_text_len(&value), expected, "{value}");
        }
    }

    #[test]
    fn validates_only_registered_schema_names() {
        let contracts = ProtocolContracts::from_schema(json!({
            "$defs": {"Document": {"type": "object"}, "Other": {"type": "object"}},
            DOCUMENTS: ["Document"]
        }))
        .unwrap();
        let document = json!({});
        assert_eq!(contracts.validate("Document", &document), Ok(()));
        assert_eq!(
            contracts.validate("Other", &document),
            Err(ContractError::InvalidShape)
        );
    }

    #[test]
    fn rejects_invalid_protocol_registries() {
        let schema = json!({"$defs": {"Document": {"type": "object"}}});
        assert!(matches!(
            ProtocolContracts::from_schema(schema.clone()),
            Err(ContractError::InvalidSchema)
        ));

        for registry in [
            json!("Document"),
            json!([]),
            json!([0]),
            json!([""]),
            json!(["document"]),
            json!(["Document/other"]),
            json!(["Unknown"]),
            json!(["Document", "Document"]),
        ] {
            let mut malformed = schema.clone();
            malformed[DOCUMENTS] = registry;
            assert!(matches!(
                ProtocolContracts::from_schema(malformed),
                Err(ContractError::InvalidSchema)
            ));
        }
    }
}
