use std::{collections::HashSet, fmt};

use serde::de::{DeserializeSeed, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde_json::Value;

/// Decode one JSON document. `serde_json::Value` keeps the last of two members with the same
/// name, and the contract requires callers to reject that ambiguity, so this decoder does.
/// Depth, number and schema limits are checked afterwards by `ProtocolContracts::validate`.
///
/// The duplicate check is a separate pass, so the document itself is decoded by serde_json
/// alone. That stays correct when another crate of the app enables serde_json features such as
/// `arbitrary_precision`, which change how numbers reach a visitor.
pub(crate) fn parse(bytes: &[u8]) -> Option<Value> {
    let mut deserializer = serde_json::Deserializer::from_slice(bytes);
    UniqueMembers.deserialize(&mut deserializer).ok()?;
    deserializer.end().ok()?;
    serde_json::from_slice(bytes).ok()
}

/// Walks a document and rejects an object that names a member twice.
#[derive(Clone, Copy)]
struct UniqueMembers;

impl<'de> DeserializeSeed<'de> for UniqueMembers {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for UniqueMembers {
    type Value = ();

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("JSON with unique object members")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let mut names = HashSet::new();
        while let Some(name) = map.next_key::<String>()? {
            if !names.insert(name) {
                return Err(A::Error::custom("duplicate JSON member"));
            }
            map.next_value_seed(self)?;
        }
        Ok(())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut sequence: A) -> Result<(), A::Error> {
        while sequence.next_element_seed(self)?.is_some() {}
        Ok(())
    }

    fn visit_bool<E: Error>(self, _: bool) -> Result<(), E> {
        Ok(())
    }

    fn visit_i64<E: Error>(self, _: i64) -> Result<(), E> {
        Ok(())
    }

    fn visit_u64<E: Error>(self, _: u64) -> Result<(), E> {
        Ok(())
    }

    fn visit_f64<E: Error>(self, _: f64) -> Result<(), E> {
        Ok(())
    }

    fn visit_str<E: Error>(self, _: &str) -> Result<(), E> {
        Ok(())
    }

    fn visit_unit<E: Error>(self) -> Result<(), E> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::parse;

    #[test]
    fn rejects_duplicate_members_at_any_depth() {
        assert_eq!(
            parse(br#"{"a":[{"b":1.5,"c":null}],"d":"x"}"#),
            Some(json!({"a": [{"b": 1.5, "c": null}], "d": "x"}))
        );
        assert_eq!(parse(br#"{"a":1,"a":1}"#), None);
        assert_eq!(parse(br#"{"a":[{"b":1,"b":2}]}"#), None);
        assert_eq!(
            parse(br#"[{"a":1},{"a":1}]"#),
            Some(json!([{"a": 1}, {"a": 1}]))
        );
    }

    #[test]
    fn rejects_invalid_text_and_trailing_data() {
        assert_eq!(parse(b"{\"a\":\"\xff\"}"), None);
        assert_eq!(parse(b"\xef\xbb\xbf{}"), None);
        assert_eq!(parse(br#"{"a":"\ud800"}"#), None);
        assert_eq!(parse(b"{} {}"), None);
        assert_eq!(parse(b""), None);
    }
}
