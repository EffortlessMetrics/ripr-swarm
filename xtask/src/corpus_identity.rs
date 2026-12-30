//! Artifact operations shared by the judged panels and the conformance kernel.
//!
//! The owner supplies the normalized DTO, choosing stable row keys, ordered
//! sequences and the fields that identify the proposition (RIPR-SPEC-0460).
//! A display document, raw checkout path or timestamp is not a portable DTO.
use std::path::Path;

use serde::de::{self, DeserializeOwned, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};

struct StrictJson(serde_json::Value);

impl<'de> Deserialize<'de> for StrictJson {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(StrictJsonVisitor)
    }
}

struct StrictJsonVisitor;

impl<'de> Visitor<'de> for StrictJsonVisitor {
    type Value = StrictJson;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("JSON without duplicate object keys")
    }

    fn visit_bool<E: de::Error>(self, value: bool) -> Result<Self::Value, E> {
        Ok(StrictJson(value.into()))
    }

    fn visit_i64<E: de::Error>(self, value: i64) -> Result<Self::Value, E> {
        Ok(StrictJson(value.into()))
    }

    fn visit_u64<E: de::Error>(self, value: u64) -> Result<Self::Value, E> {
        Ok(StrictJson(value.into()))
    }

    fn visit_f64<E: de::Error>(self, value: f64) -> Result<Self::Value, E> {
        serde_json::Number::from_f64(value)
            .map(serde_json::Value::Number)
            .map(StrictJson)
            .ok_or_else(|| E::custom("non-finite JSON number"))
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
        Ok(StrictJson(value.into()))
    }

    fn visit_string<E: de::Error>(self, value: String) -> Result<Self::Value, E> {
        Ok(StrictJson(value.into()))
    }

    fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(StrictJson(serde_json::Value::Null))
    }

    fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(StrictJson(serde_json::Value::Null))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut sequence: A) -> Result<Self::Value, A::Error> {
        let mut values = Vec::new();
        while let Some(StrictJson(value)) = sequence.next_element()? {
            values.push(value);
        }
        Ok(StrictJson(serde_json::Value::Array(values)))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut values = serde_json::Map::new();
        while let Some(key) = map.next_key::<String>()? {
            let StrictJson(value) = map.next_value()?;
            if values.insert(key.clone(), value).is_some() {
                return Err(de::Error::custom(format!("duplicate object key `{key}`")));
            }
        }
        Ok(StrictJson(serde_json::Value::Object(values)))
    }
}

pub(crate) fn parse_json_without_duplicate_keys(
    body: &str,
) -> Result<serde_json::Value, serde_json::Error> {
    let mut deserializer = serde_json::Deserializer::from_str(body);
    let StrictJson(value) = StrictJson::deserialize(&mut deserializer)?;
    deserializer.end()?;
    Ok(value)
}

/// Deserialize directly into a schema with `deny_unknown_fields`. TOML's
/// parser rejects duplicate keys. The schema owns nullability and defaults.
pub(crate) fn parse_toml<T: DeserializeOwned>(body: &str, path: &Path) -> Result<T, String> {
    toml::from_str(body).map_err(|error| format!("parse {}: {error}", path.display()))
}

/// Normalize separators after the caller establishes the repository-relative
/// location. Path containment and file access are separate validation steps.
pub(crate) fn normalize_path(path: &Path) -> String {
    repo_policy::normalize_slashes(&path.to_string_lossy())
}

/// Keep violations deterministic across traversal orders and repeated checks.
pub(crate) fn order_diagnostics(messages: &mut Vec<String>) {
    messages.sort();
    messages.dedup();
}

/// Hash the exact supplied bytes. Python panel reports retain bare hex.
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// Hash the exact supplied bytes with the Rust panel's algorithm prefix.
pub(crate) fn sha256_bytes(bytes: &[u8]) -> String {
    format!("sha256:{}", sha256_hex(bytes))
}

/// Hash the compact wire encoding of a normalized identity. Field declaration
/// order and arrays are significant. Use sorted maps and sets for unordered
/// fields. Pretty-printed artifacts are hashed separately with `sha256_bytes`.
pub(crate) fn semantic_sha256<T: Serialize>(identity: &T) -> Result<String, serde_json::Error> {
    serde_json::to_vec(identity).map(|bytes| sha256_bytes(&bytes))
}

#[cfg(test)]
mod tests;
