//! A fail-closed checker for the JSON Schema keywords the small published
//! schemas use, for integration tests that validate bytes the real `ripr`
//! binary wrote.
//!
//! Wire it per target with
//! `#[path = "common/published_schema.rs"] mod published_schema;`.
//!
//! It is deliberately not a general validator. `unsupported_keywords` reports
//! every keyword a schema uses that `check` does not evaluate, and a target
//! must assert that list is empty, so a schema that grows a keyword cannot be
//! under-checked silently. `cargo xtask check-verification-contracts` runs the
//! repository's full validator over committed fixtures; this module is the
//! producer-byte side.

use serde_json::{Map, Value};
use std::path::Path;

/// Read one published schema by its repository-relative path.
pub fn read(repo_relative: &str) -> Result<Value, String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(repo_relative);
    let text = std::fs::read_to_string(&path)
        .map_err(|error| format!("read {}: {error}", path.display()))?;
    serde_json::from_str(&text).map_err(|error| format!("parse {}: {error}", path.display()))
}

/// Check `value` against `schema`, resolving `$ref` against `root`.
pub fn check(value: &Value, schema: &Value, root: &Value, location: &str) -> Result<(), String> {
    if let Some(allowed) = schema.as_bool() {
        return if allowed {
            Ok(())
        } else {
            Err(format!("{location}: rejected by false schema"))
        };
    }
    if let Some(reference) = schema.get("$ref").and_then(Value::as_str) {
        let pointer = reference.strip_prefix('#').ok_or_else(|| {
            format!("{location}: only local references are supported, got {reference}")
        })?;
        let resolved = root
            .pointer(pointer)
            .ok_or_else(|| format!("{location}: unresolved schema reference {reference}"))?;
        // `$ref` does not suppress its siblings; they are checked below.
        check(value, resolved, root, location)?;
    }
    if let Some(expected) = schema.get("const")
        && value != expected
    {
        return Err(format!(
            "{location}: expected const {expected}, got {value}"
        ));
    }
    if let Some(allowed) = schema.get("enum").and_then(Value::as_array)
        && !allowed.iter().any(|candidate| candidate == value)
    {
        return Err(format!(
            "{location}: {value} is not one of the {} allowed values",
            allowed.len()
        ));
    }
    if let Some(expected) = schema.get("type") {
        check_type(value, expected, location)?;
    }
    for branch in schema
        .get("allOf")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        check(value, branch, root, location)?;
    }
    if let Some(branches) = schema.get("oneOf").and_then(Value::as_array) {
        let matched = branches
            .iter()
            .filter(|branch| check(value, branch, root, location).is_ok())
            .count();
        if matched != 1 {
            return Err(format!(
                "{location}: matched {matched} of {} oneOf branches, expected exactly 1",
                branches.len()
            ));
        }
    }
    if let Some(branches) = schema.get("anyOf").and_then(Value::as_array)
        && !branches
            .iter()
            .any(|branch| check(value, branch, root, location).is_ok())
    {
        return Err(format!(
            "{location}: matched none of {} anyOf branches",
            branches.len()
        ));
    }
    if let Some(negated) = schema.get("not")
        && check(value, negated, root, location).is_ok()
    {
        return Err(format!("{location}: matched a `not` schema {negated}"));
    }
    if let Some(condition) = schema.get("if") {
        let branch = if check(value, condition, root, location).is_ok() {
            "then"
        } else {
            "else"
        };
        if let Some(consequence) = schema.get(branch) {
            check(value, consequence, root, location)
                .map_err(|error| format!("{error} (in the `{branch}` branch)"))?;
        }
    }
    check_bound(value, schema, "minimum", std::cmp::Ordering::Less, location)?;
    check_bound(
        value,
        schema,
        "maximum",
        std::cmp::Ordering::Greater,
        location,
    )?;
    if let Some(object) = value.as_object() {
        check_object(object, schema, root, location)?;
    }
    if let Some(items) = value.as_array() {
        check_array(items, schema, root, location)?;
    }
    if let Some(text) = value.as_str() {
        check_string(text, schema, location)?;
    }
    Ok(())
}

/// `minimum` / `maximum` over every JSON number, failing closed: integers
/// compare exactly across the signed and unsigned ranges, anything else as
/// `f64`, and a bound that is not a number is an error rather than a skip.
fn check_bound(
    value: &Value,
    schema: &Value,
    keyword: &str,
    violation: std::cmp::Ordering,
    location: &str,
) -> Result<(), String> {
    let Some(bound) = schema.get(keyword) else {
        return Ok(());
    };
    if !bound.is_number() {
        return Err(format!("{location}: unsupported `{keyword}` value {bound}"));
    }
    if !value.is_number() {
        return Ok(());
    }
    let exact = |number: &Value| {
        number
            .as_i64()
            .map(i128::from)
            .or_else(|| number.as_u64().map(i128::from))
    };
    let ordering = match (exact(value), exact(bound)) {
        (Some(number), Some(limit)) => number.cmp(&limit),
        _ => {
            let number = value.as_f64().unwrap_or(f64::NAN);
            let limit = bound.as_f64().unwrap_or(f64::NAN);
            number.partial_cmp(&limit).ok_or_else(|| {
                format!("{location}: cannot compare {value} with `{keyword}` {bound}")
            })?
        }
    };
    if ordering == violation {
        let side = if keyword == "minimum" {
            "below"
        } else {
            "above"
        };
        return Err(format!("{location}: {value} is {side} {keyword} {bound}"));
    }
    Ok(())
}

fn check_type(value: &Value, expected: &Value, location: &str) -> Result<(), String> {
    let names: Vec<&str> = match expected {
        Value::String(name) => vec![name.as_str()],
        Value::Array(names) => names.iter().filter_map(Value::as_str).collect(),
        _ => {
            return Err(format!(
                "{location}: unsupported `type` declaration {expected}"
            ));
        }
    };
    for name in &names {
        let matched = match *name {
            "object" => value.is_object(),
            "array" => value.is_array(),
            "string" => value.is_string(),
            "boolean" => value.is_boolean(),
            "null" => value.is_null(),
            "integer" => value.is_i64() || value.is_u64(),
            "number" => value.is_number(),
            other => {
                return Err(format!("{location}: unsupported `type` value `{other}`"));
            }
        };
        if matched {
            return Ok(());
        }
    }
    Err(format!(
        "{location}: {value} is not of type {}",
        names.join(" or ")
    ))
}

fn check_object(
    object: &Map<String, Value>,
    schema: &Value,
    root: &Value,
    location: &str,
) -> Result<(), String> {
    let empty = Map::new();
    let properties = schema
        .get("properties")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    for required in schema
        .get("required")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let field = required
            .as_str()
            .ok_or_else(|| format!("{location}: schema required entries must be strings"))?;
        if !object.contains_key(field) {
            return Err(format!("{location}: missing required field `{field}`"));
        }
    }
    if let Some(minimum) = schema.get("minProperties").and_then(Value::as_u64)
        && (object.len() as u64) < minimum
    {
        return Err(format!("{location}: fewer than {minimum} properties"));
    }
    if let Some(dependencies) = schema.get("dependentRequired").and_then(Value::as_object) {
        for (field, required) in dependencies {
            if object.contains_key(field) {
                for dependency in required
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                {
                    if !object.contains_key(dependency) {
                        return Err(format!("{location}: `{field}` requires `{dependency}`"));
                    }
                }
            }
        }
    }
    match schema.get("additionalProperties") {
        None => {}
        Some(Value::Bool(false)) => {
            for field in object.keys() {
                if !properties.contains_key(field) {
                    return Err(format!(
                        "{location}: emitted `{field}`, which the published schema does not declare"
                    ));
                }
            }
        }
        Some(Value::Bool(true)) => {}
        Some(extra) if extra.is_object() => {
            for (field, emitted) in object {
                if !properties.contains_key(field) {
                    check(emitted, extra, root, &format!("{location}.{field}"))?;
                }
            }
        }
        Some(other) => {
            return Err(format!(
                "{location}: unsupported `additionalProperties` value {other}"
            ));
        }
    }
    for (field, declared) in properties {
        if let Some(emitted) = object.get(field) {
            check(emitted, declared, root, &format!("{location}.{field}"))?;
        }
    }
    Ok(())
}

fn check_array(
    items: &[Value],
    schema: &Value,
    root: &Value,
    location: &str,
) -> Result<(), String> {
    // Draft 2020-12: `prefixItems` binds a schema to each leading position,
    // and `items` then applies only to the positions after the prefix.
    let prefix = schema
        .get("prefixItems")
        .map(|prefix| {
            prefix
                .as_array()
                .ok_or_else(|| format!("{location}: unsupported `prefixItems` value {prefix}"))
        })
        .transpose()?
        .map_or(&[][..], Vec::as_slice);
    for (index, (item, item_schema)) in items.iter().zip(prefix).enumerate() {
        check(item, item_schema, root, &format!("{location}[{index}]"))?;
    }
    if let Some(item_schema) = schema.get("items") {
        for (index, item) in items.iter().enumerate().skip(prefix.len()) {
            check(item, item_schema, root, &format!("{location}[{index}]"))?;
        }
    }
    let count = items.len() as u64;
    if let Some(minimum) = schema.get("minItems").and_then(Value::as_u64)
        && count < minimum
    {
        return Err(format!(
            "{location}: {count} items is below minItems {minimum}"
        ));
    }
    if let Some(maximum) = schema.get("maxItems").and_then(Value::as_u64)
        && count > maximum
    {
        return Err(format!(
            "{location}: {count} items is above maxItems {maximum}"
        ));
    }
    if schema.get("uniqueItems").and_then(Value::as_bool) == Some(true) {
        for (index, item) in items.iter().enumerate() {
            if items.iter().take(index).any(|earlier| earlier == item) {
                return Err(format!("{location}[{index}]: duplicate item {item}"));
            }
        }
    }
    Ok(())
}

fn check_string(text: &str, schema: &Value, location: &str) -> Result<(), String> {
    if let Some(minimum) = schema.get("minLength").and_then(Value::as_u64)
        && (text.chars().count() as u64) < minimum
    {
        return Err(format!("{location}: shorter than minLength {minimum}"));
    }
    if let Some(maximum) = schema.get("maxLength").and_then(Value::as_u64)
        && (text.chars().count() as u64) > maximum
    {
        return Err(format!("{location}: longer than maxLength {maximum}"));
    }
    if let Some(pattern) = schema.get("pattern").and_then(Value::as_str) {
        match pattern {
            SHA256_DIGEST_PATTERN | HEX_DIGEST_PATTERN => {
                let hex = if pattern == SHA256_DIGEST_PATTERN {
                    text.strip_prefix("sha256:").unwrap_or("")
                } else {
                    text
                };
                let lowercase_hex = hex
                    .chars()
                    .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c));
                if hex.len() != 64 || !lowercase_hex {
                    return Err(format!("{location}: {text:?} does not match {pattern}"));
                }
            }
            SEAM_ID_PATTERN => {
                let lowercase_hex = text
                    .chars()
                    .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c));
                if text.len() != 16 || !lowercase_hex {
                    return Err(format!("{location}: {text:?} does not match {pattern}"));
                }
            }
            LONG_FLAG_PATTERN => {
                let mut rest = text.strip_prefix("--").unwrap_or("").chars();
                if !rest.next().is_some_and(|first| first.is_ascii_lowercase()) {
                    return Err(format!("{location}: {text:?} does not match {pattern}"));
                }
            }
            AFTER_PHASE_COMMAND_PATTERN => {
                if !text.starts_with("ripr agent repair ") || !text.contains("--phase after") {
                    return Err(format!("{location}: {text:?} does not match {pattern}"));
                }
            }
            WORKFLOW_PACKET_PATH_PATTERN => {
                if !text.ends_with("target/ripr/workflow/agent-packet.json") {
                    return Err(format!("{location}: {text:?} does not match {pattern}"));
                }
            }
            GAP_WORKFLOW_PACKET_PATH_PATTERN => {
                if !text.ends_with("target/ripr/workflow/gap-repair-packet.json") {
                    return Err(format!("{location}: {text:?} does not match {pattern}"));
                }
            }
            RELATIVE_WORKDIR_PATTERN => {
                if !is_relative_working_directory(text) {
                    return Err(format!("{location}: {text:?} does not match {pattern}"));
                }
            }
            GENERATED_AT_PATTERN => {
                let digits = text.strip_prefix("unix_ms:");
                let matched = text == "unavailable"
                    || digits
                        .is_some_and(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()));
                if !matched {
                    return Err(format!("{location}: {text:?} does not match {pattern}"));
                }
            }
            UNIX_MS_PATTERN => {
                let matched = text
                    .strip_prefix("unix_ms:")
                    .is_some_and(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()));
                if !matched {
                    return Err(format!("{location}: {text:?} does not match {pattern}"));
                }
            }
            SNAPSHOT_PREFIX_PATTERN => {
                if !text.starts_with("snapshot:") {
                    return Err(format!("{location}: {text:?} does not match {pattern}"));
                }
            }
            other => {
                return Err(format!(
                    "{location}: unsupported `pattern` {other:?}; this checker only evaluates {SHA256_DIGEST_PATTERN:?}, {HEX_DIGEST_PATTERN:?}, {SEAM_ID_PATTERN:?}, {LONG_FLAG_PATTERN:?}, {AFTER_PHASE_COMMAND_PATTERN:?}, {WORKFLOW_PACKET_PATH_PATTERN:?}, {GAP_WORKFLOW_PACKET_PATH_PATTERN:?}, {RELATIVE_WORKDIR_PATTERN:?}, {GENERATED_AT_PATTERN:?}, {UNIX_MS_PATTERN:?} and {SNAPSHOT_PREFIX_PATTERN:?}"
                ));
            }
        }
    }
    Ok(())
}

/// The regular expressions this checker evaluates. Any other `pattern` is an
/// error at check time, never an assumed match.
pub const SHA256_DIGEST_PATTERN: &str = "^sha256:[0-9a-f]{64}$";
/// A bare lowercase-hex SHA-256 digest.
pub const HEX_DIGEST_PATTERN: &str = "^[0-9a-f]{64}$";
/// A repo seam id: 16 lowercase hex digits (FNV-1a 64-bit).
pub const SEAM_ID_PATTERN: &str = "^[0-9a-f]{16}$";
/// Unanchored at the end: a long flag is `--` then a lowercase letter, then
/// anything.
pub const LONG_FLAG_PATTERN: &str = "^--[a-z]";
/// The `ripr agent repair ... --phase after` command a repair start names
/// (`agent-packet.schema.json` `repair_start`); the `.*` is any root, attempt and suffix.
pub const AFTER_PHASE_COMMAND_PATTERN: &str = "^ripr agent repair .*--phase after";
/// The root-resolved workflow packet path a repair start renders from.
pub const WORKFLOW_PACKET_PATH_PATTERN: &str = "target/ripr/workflow/agent-packet\\.json$";
/// The root-resolved gap packet path a gap-bound repair start renders from
/// (`agent-gap-packet.schema.json` `gap_repair_attempt`).
pub const GAP_WORKFLOW_PACKET_PATH_PATTERN: &str = "target/ripr/workflow/gap-repair-packet\\.json$";
/// A report timestamp: `unix_ms:` then one or more ASCII digits, or the
/// literal `unavailable`. Anchored at both ends.
pub const GENERATED_AT_PATTERN: &str = "^(unix_ms:[0-9]+|unavailable)$";
/// A render timestamp with no `unavailable` form: `unix_ms:` then one or more
/// ASCII digits, anchored at both ends.
pub const UNIX_MS_PATTERN: &str = "^unix_ms:[0-9]+$";
/// A snapshot identity: anything starting with `snapshot:`.
pub const SNAPSHOT_PREFIX_PATTERN: &str = "^snapshot:";
/// A relative working directory, as `repair-assurance.schema.json` publishes
/// it, read with ECMAScript regex semantics (the JSON Schema dialect): `.`
/// matches no line terminator (LF, CR, U+2028, U+2029); `[^\\/]+:` needs at
/// least one character before the colon, so a first segment such as
/// `:literal` passes while `c:` or `https:` does not; no leading `/` or `\\`;
/// and no `..` segment.
pub const RELATIVE_WORKDIR_PATTERN: &str =
    r"^(?![^\\/]+:)(?![\\/])(?!.*(?:^|[\\/])\.\.(?:[\\/]|$)).+$";

fn is_relative_working_directory(text: &str) -> bool {
    let is_separator = |c: char| c == '/' || c == '\\';
    let first_segment = text.split(is_separator).next().unwrap_or("");
    let line_terminator = |c: char| matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}');
    !text.is_empty()
        && !text.contains(line_terminator)
        && !first_segment.chars().skip(1).any(|c| c == ':')
        && !text.starts_with(is_separator)
        && !text.split(is_separator).any(|segment| segment == "..")
}

const SUPPORTED_KEYWORDS: &[&str] = &[
    "$defs",
    "$id",
    "$ref",
    "$schema",
    "additionalProperties",
    "allOf",
    "anyOf",
    "const",
    "dependentRequired",
    "description",
    "else",
    "enum",
    "if",
    "items",
    "maxItems",
    "maxLength",
    "maximum",
    "minItems",
    "minLength",
    "minProperties",
    "minimum",
    "not",
    "oneOf",
    "pattern",
    "prefixItems",
    "properties",
    "required",
    "then",
    "title",
    "type",
    "uniqueItems",
];

/// Every keyword `schema` uses that `check` does not evaluate, in document
/// order. Only schema positions are walked: a `properties` or `$defs` map
/// holds names beside schemas, so its keys are never read as keywords.
pub fn unsupported_keywords(schema: &Value) -> Vec<String> {
    let mut found = Vec::new();
    collect_unsupported(schema, &mut found);
    found
}

fn collect_unsupported(schema: &Value, found: &mut Vec<String>) {
    let Some(object) = schema.as_object() else {
        return;
    };
    for (keyword, nested) in object {
        match keyword.as_str() {
            "properties" | "$defs" => {
                for member in nested.as_object().into_iter().flat_map(Map::values) {
                    collect_unsupported(member, found);
                }
            }
            "items" | "if" | "then" | "else" | "not" | "additionalProperties" => {
                collect_unsupported(nested, found)
            }
            "allOf" | "anyOf" | "oneOf" | "prefixItems" => {
                for member in nested.as_array().into_iter().flatten() {
                    collect_unsupported(member, found);
                }
            }
            "pattern"
                if !matches!(
                    nested.as_str(),
                    Some(
                        SHA256_DIGEST_PATTERN
                            | HEX_DIGEST_PATTERN
                            | SEAM_ID_PATTERN
                            | LONG_FLAG_PATTERN
                            | AFTER_PHASE_COMMAND_PATTERN
                            | WORKFLOW_PACKET_PATH_PATTERN
                            | GAP_WORKFLOW_PACKET_PATH_PATTERN
                            | RELATIVE_WORKDIR_PATTERN
                            | GENERATED_AT_PATTERN
                            | UNIX_MS_PATTERN
                            | SNAPSHOT_PREFIX_PATTERN
                    )
                ) =>
            {
                found.push(format!("pattern {nested}"));
            }
            other if SUPPORTED_KEYWORDS.contains(&other) => {}
            other => found.push(other.to_string()),
        }
    }
}
