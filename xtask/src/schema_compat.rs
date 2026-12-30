//! Base-ref compatibility check for published JSON Schemas (#1720).
//!
//! `check-verification-contracts` proves each schema's pinned version agrees
//! with its producer and the docs table. It cannot notice a schema that got
//! *stricter* for existing consumers while keeping the same version. This
//! module compares every published schema in the working tree with the same
//! file at the merge base and reports breaking edits that did not bump
//! `properties.schema_version.const`.
//!
//! The comparison is deliberately conservative: when it cannot prove an edit
//! is a widening, it calls it breaking. A version bump is the explicit,
//! reviewable way to accept a breaking change. Annotation keywords
//! (`description`, `title`, `examples`, ...) never count.

use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const ANNOTATIONS: &[&str] = &[
    "description",
    "title",
    "$comment",
    "examples",
    "default",
    "deprecated",
    "readOnly",
    "writeOnly",
];

/// Outcome of comparing one schema against its base.
#[derive(Debug, PartialEq)]
pub(crate) enum Compat {
    /// Nothing breaking, or breaking edits accepted by a version bump.
    Compatible { bumped: bool, breaking: usize },
    /// Breaking edits with no version bump.
    Violations(Vec<String>),
}

/// Published schemas whose documents carry their pinned version under a key
/// other than `schema_version`. The `ripr context` packet keeps its
/// documented top-level `version` key (#5081); renaming it on the wire would
/// be its own migration. Every other schema pins `schema_version`.
pub(crate) const VERSION_KEY_OVERRIDES: &[(&str, &str)] =
    &[("schemas/ripr/context.schema.json", "version")];

/// The top-level property that pins the version of the schema at `rel`.
pub(crate) fn version_key(rel: &str) -> &'static str {
    VERSION_KEY_OVERRIDES
        .iter()
        .find(|(path, _)| *path == rel)
        .map_or("schema_version", |(_, key)| key)
}

/// `assess` for a schema that pins its version under `key`: the pin and any
/// `schema_version` property swap names in both copies first, so a changed
/// pin is the same sanctioned bump signal under either key, and a separate
/// `schema_version` property is still compared (under `key`'s name) rather
/// than overwritten.
#[cfg(test)]
pub(crate) fn assess_with_version_key(old: &Value, new: &Value, key: &str) -> Compat {
    assess_with_version_key_and_sensitive_paths(old, new, key, &BTreeSet::new())
}

fn assess_with_version_key_and_sensitive_paths(
    old: &Value,
    new: &Value,
    key: &str,
    sensitive_paths: &BTreeSet<String>,
) -> Compat {
    if key == "schema_version" {
        return assess_with_sensitive_paths(old, new, sensitive_paths);
    }
    let swap = |name: &str| match name {
        "schema_version" => Some(key),
        other if other == key => Some("schema_version"),
        _ => None,
    };
    let rename = |schema: &Value| {
        let mut schema = schema.clone();
        if let Some(properties) = schema.get_mut("properties").and_then(Value::as_object_mut) {
            let pin = properties.remove(key);
            let declared = properties.remove("schema_version");
            if let Some(pin) = pin {
                properties.insert("schema_version".to_string(), pin);
            }
            if let Some(declared) = declared {
                properties.insert(key.to_string(), declared);
            }
        }
        if let Some(required) = schema.get_mut("required").and_then(Value::as_array_mut) {
            for name in required.iter_mut() {
                if let Some(swapped) = name.as_str().and_then(swap) {
                    *name = Value::String(swapped.to_string());
                }
            }
        }
        schema
    };
    assess_with_sensitive_paths(&rename(old), &rename(new), sensitive_paths)
}

/// Compare `old` to `new` and decide whether the edit is acceptable.
#[cfg(test)]
pub(crate) fn assess(old: &Value, new: &Value) -> Compat {
    assess_with_sensitive_paths(old, new, &BTreeSet::new())
}

fn assess_with_sensitive_paths(
    old: &Value,
    new: &Value,
    sensitive_paths: &BTreeSet<String>,
) -> Compat {
    let mut breaking = Vec::new();
    compare_with_sensitive_paths(old, new, "#", &mut breaking, sensitive_paths);
    // Only a changed pin counts; deleting the pin is not a bump.
    let bumped = matches!(
        (version_const(old), version_const(new)),
        (Some(o), Some(n)) if o != n
    );
    if breaking.is_empty() || bumped {
        Compat::Compatible {
            bumped,
            breaking: breaking.len(),
        }
    } else {
        Compat::Violations(breaking)
    }
}

fn version_const(schema: &Value) -> Option<&Value> {
    schema.pointer("/properties/schema_version/const")
}

fn type_set(value: &Value) -> BTreeSet<String> {
    match value {
        Value::String(name) => BTreeSet::from([name.clone()]),
        Value::Array(items) => items
            .iter()
            .filter_map(|item| item.as_str().map(str::to_string))
            .collect(),
        _ => BTreeSet::new(),
    }
}

/// Keywords whose values are one schema. Draft-07 array-form `items` is
/// handled by the array recursion in `strip_annotations`.
const SCHEMA_VALUE_KEYWORDS: &[&str] = &[
    "items",
    "additionalItems",
    "contains",
    "additionalProperties",
    "unevaluatedItems",
    "unevaluatedProperties",
    "propertyNames",
    "if",
    "then",
    "else",
    "not",
    "contentSchema",
];

/// Keywords whose values are arrays of schemas.
const SCHEMA_LIST_KEYWORDS: &[&str] = &["allOf", "anyOf", "oneOf", "prefixItems"];

/// Keywords whose values are maps from property, pattern or definition names
/// to schemas. The map keys are data names, never annotation keywords.
const SCHEMA_MAP_KEYWORDS: &[&str] = &[
    "$defs",
    "definitions",
    "properties",
    "patternProperties",
    "dependentSchemas",
];

fn strip_schema_map_annotations(value: &Value) -> Value {
    let Some(names) = value.as_object() else {
        return value.clone();
    };
    Value::Object(
        names
            .iter()
            .map(|(name, schema)| (name.clone(), strip_annotations(schema)))
            .collect(),
    )
}

/// Strip annotations in one keyword value while carrying the parent keyword's
/// context. `dependencies` is a property-name map whose array values are
/// property-name data and whose object or boolean values are schemas;
/// `dependentRequired` is property-name data throughout.
fn strip_keyword_annotations(key: &str, value: &Value) -> Value {
    match key {
        // `const` and `enum` hold instance data, not nested schemas: an
        // object value's `description` key is data.
        "const" | "enum" => value.clone(),
        "dependencies" => {
            let Some(names) = value.as_object() else {
                return value.clone();
            };
            Value::Object(
                names
                    .iter()
                    .map(|(name, dependency)| {
                        let dependency = if dependency.is_array() {
                            dependency.clone()
                        } else {
                            strip_annotations(dependency)
                        };
                        (name.clone(), dependency)
                    })
                    .collect(),
            )
        }
        "dependentRequired" => value.clone(),
        key if SCHEMA_MAP_KEYWORDS.contains(&key) => strip_schema_map_annotations(value),
        key if SCHEMA_VALUE_KEYWORDS.contains(&key) || SCHEMA_LIST_KEYWORDS.contains(&key) => {
            strip_annotations(value)
        }
        // Unknown keyword values are opaque data: because their schema
        // positions cannot be known, object keys inside them cannot be
        // proved to be annotations. Compare them exactly instead.
        _ => value.clone(),
    }
}

/// Copy of `value` with annotation keywords removed at every recognized
/// schema depth, so verbatim comparisons ignore wording-only edits. Keys of
/// property, pattern and definition-name maps are data names, not keywords:
/// a property called `description` keeps its constraints.
fn strip_annotations(value: &Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(key, _)| !ANNOTATIONS.contains(&key.as_str()))
                .map(|(key, value)| (key.clone(), strip_keyword_annotations(key, value)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(strip_annotations).collect()),
        other => other.clone(),
    }
}

/// `true`, absent, or an object schema with no constraining keyword.
fn accepts_everything(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Bool(true)) => true,
        Some(Value::Object(map)) => map.keys().all(|key| ANNOTATIONS.contains(&key.as_str())),
        _ => false,
    }
}

/// Whether a schema or any schema nested in a schema keyword uses a reference
/// keyword. Instance payloads (`const`, `enum`, annotations) and property
/// names are not schemas and are not scanned. References can fail resolution
/// before boolean short-circuiting reaches the retained arm, so an added arm
/// containing one is outside the widening proof.
fn contains_reference(schema: &Value) -> bool {
    let Some(object) = schema.as_object() else {
        return false;
    };
    if object
        .keys()
        .any(|key| matches!(key.as_str(), "$ref" | "$dynamicRef" | "$recursiveRef"))
    {
        return true;
    }
    object.iter().any(|(key, value)| match key.as_str() {
        // Draft-07 `dependencies` values are either arrays of property names
        // (instance data) or schemas. `contains_reference` ignores the arrays.
        key if SCHEMA_MAP_KEYWORDS.contains(&key) || key == "dependencies" => value
            .as_object()
            .is_some_and(|children| children.values().any(contains_reference)),
        key if SCHEMA_VALUE_KEYWORDS.contains(&key) || SCHEMA_LIST_KEYWORDS.contains(&key) => {
            contains_reference(value)
                || value
                    .as_array()
                    .is_some_and(|children| children.iter().any(contains_reference))
        }
        _ => false,
    })
}

/// `new` is `{"anyOf": [old, ..]}`: every document `old` accepted still passes
/// through the arm that repeats it, whatever the other arms ask (#13673).
fn adds_any_of_alternatives(old: &Value, new: &Value) -> bool {
    let new = strip_annotations(new);
    let Some(arms) = new
        .as_object()
        .filter(|map| map.len() == 1)
        .and_then(|map| map.get("anyOf"))
        .and_then(Value::as_array)
    else {
        return false;
    };
    let retained = strip_annotations(old);
    arms.iter().all(|arm| {
        (arm.is_object() || arm.is_boolean()) && (*arm == retained || !contains_reference(arm))
    }) && arms.contains(&retained)
}

fn number(value: Option<&Value>) -> Option<f64> {
    value.and_then(Value::as_f64)
}

/// A properties-only branch is satisfied by every formerly valid instance if
/// each named scalar guard was already required whenever that property existed.
/// Missing properties still satisfy the branch. Exclude references and other
/// context-dependent keywords whose meaning can change when moved.
fn repeats_scalar_properties(old: &serde_json::Map<String, Value>, branch: &Value) -> bool {
    let Some(branch) = branch.as_object().filter(|branch| branch.len() == 1) else {
        return false;
    };
    let Some(properties) = branch.get("properties").and_then(Value::as_object) else {
        return false;
    };
    let Some(previous) = old.get("properties").and_then(Value::as_object) else {
        return false;
    };
    !properties.is_empty()
        && properties.iter().all(|(name, guard)| {
            let Some(guard) = guard.as_object().filter(|g| !g.is_empty()) else {
                return false;
            };
            let Some(prior) = previous.get(name).and_then(Value::as_object) else {
                return false;
            };
            guard.iter().all(|(keyword, value)| {
                matches!(keyword.as_str(), "type" | "minLength")
                    && prior.get(keyword) == Some(value)
            })
        })
}

fn valid_required_names(value: &Value) -> bool {
    let Some(names) = value.as_array() else {
        return false;
    };
    let mut seen = BTreeSet::new();
    !names.is_empty()
        && names
            .iter()
            .all(|name| name.as_str().is_some_and(|name| seen.insert(name)))
}

/// Once another arm covers every old instance, this sibling only has to be a
/// well-formed predicate. Keep references, branching combinators and unknown keywords
/// outside this proof; their evaluation may depend on the surrounding schema.
fn supported_additive_arm(schema: &Value, remaining_depth: usize) -> bool {
    let Some(depth) = remaining_depth.checked_sub(1) else {
        return false;
    };
    schema.as_object().is_some_and(|object| {
        object.iter().all(|(key, value)| match key.as_str() {
            "const" => true,
            "description" => value.is_string(),
            "type" => value.as_str() == Some("string"),
            "additionalProperties" => value.is_boolean(),
            "required" => valid_required_names(value),
            "minItems" | "maxItems" => value.as_u64().is_some(),
            "items" | "not" => supported_additive_arm(value, depth),
            "properties" => value.as_object().is_some_and(|properties| {
                properties
                    .values()
                    .all(|child| supported_additive_arm(child, depth))
            }),
            _ => false,
        })
    })
}

fn escape_pointer_segment(segment: &str) -> String {
    segment.replace('~', "~0").replace('/', "~1")
}

fn unescape_pointer_segment(segment: &str) -> String {
    // JSON Pointer unescaping must resolve `~1` before `~0`, so `~01`
    // becomes the literal two-character text `~1` rather than `/`.
    segment.replace("~1", "/").replace("~0", "~")
}

fn percent_decode(segment: &str) -> Option<String> {
    let bytes = segment.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len() {
                return None;
            }
            let hex = |byte| match byte {
                b'0'..=b'9' => Some(byte - b'0'),
                b'a'..=b'f' => Some(byte - b'a' + 10),
                b'A'..=b'F' => Some(byte - b'A' + 10),
                _ => None,
            };
            decoded.push(hex(bytes[index + 1])? * 16 + hex(bytes[index + 2])?);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(decoded).ok()
}

/// Canonical form of a local JSON-pointer reference (`#/a/b`), or `None`
/// for anchors, external documents and invalid fragments. Canonical escaping
/// lets use sites, referenced targets and comparison paths compare exactly.
fn local_ref_target(reference: &str) -> Option<String> {
    let fragment = reference.strip_prefix('#')?;
    if fragment.is_empty() {
        return Some("#".to_string());
    }
    if !fragment.starts_with('/') {
        return None;
    }
    let mut target = String::from("#");
    for encoded in fragment.split('/').skip(1) {
        let decoded = percent_decode(encoded)?;
        let segment = unescape_pointer_segment(&decoded);
        target.push('/');
        target.push_str(&escape_pointer_segment(&segment));
    }
    Some(target)
}

fn has_uri_scheme(reference: &str) -> bool {
    let mut chars = reference.chars();
    if !chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic())
    {
        return false;
    }
    for character in chars {
        if character == ':' {
            return true;
        }
        if !(character.is_ascii_alphanumeric() || matches!(character, '+' | '-' | '.')) {
            return false;
        }
    }
    false
}

/// Repository-relative target of a local or relative-file JSON reference.
/// Absolute URIs and non-pointer fragments are outside the published-schema
/// graph this checker can compare, so they are not sensitivity inputs.
fn schema_ref_target(from_schema: &str, reference: &str) -> Option<(String, String)> {
    let (file, fragment) = reference
        .split_once('#')
        .map_or((reference, ""), |(file, fragment)| (file, fragment));
    let pointer = local_ref_target(&format!("#{fragment}"))?;
    if file.is_empty() {
        return Some((from_schema.to_string(), pointer));
    }
    if file.starts_with('/') || has_uri_scheme(file) {
        return None;
    }
    let mut parts: Vec<String> = match from_schema.rsplit_once('/') {
        Some((directory, _)) => directory.split('/').map(str::to_string).collect(),
        None => Vec::new(),
    };
    for encoded in file.split('/') {
        if encoded.is_empty() || encoded == "." {
            continue;
        }
        if encoded == ".." {
            parts.pop()?;
            continue;
        }
        let segment = percent_decode(encoded)?;
        if segment.contains('/') {
            return None;
        }
        parts.push(segment);
    }
    if parts.is_empty() {
        None
    } else {
        Some((parts.join("/"), pointer))
    }
}

fn collect_schema_ref_targets(
    value: &Value,
    from_schema: &str,
    targets: &mut BTreeSet<(String, String)>,
) {
    match value {
        Value::Object(map) => {
            if let Some(reference) = map.get("$ref").and_then(Value::as_str)
                && let Some(target) = schema_ref_target(from_schema, reference)
            {
                targets.insert(target);
            }
            for child in map.values() {
                collect_schema_ref_targets(child, from_schema, targets);
            }
        }
        Value::Array(items) => {
            for child in items {
                collect_schema_ref_targets(child, from_schema, targets);
            }
        }
        _ => {}
    }
}

fn collect_one_of_schema_ref_targets(
    value: &Value,
    in_one_of: bool,
    from_schema: &str,
    targets: &mut BTreeSet<(String, String)>,
) {
    match value {
        Value::Object(map) => {
            if in_one_of
                && let Some(reference) = map.get("$ref").and_then(Value::as_str)
                && let Some(target) = schema_ref_target(from_schema, reference)
            {
                targets.insert(target);
            }
            for (key, child) in map {
                if key == "oneOf"
                    && let Some(arms) = child.as_array()
                {
                    for arm in arms {
                        collect_one_of_schema_ref_targets(arm, true, from_schema, targets);
                    }
                } else {
                    collect_one_of_schema_ref_targets(child, in_one_of, from_schema, targets);
                }
            }
        }
        Value::Array(items) => {
            for child in items {
                collect_one_of_schema_ref_targets(child, in_one_of, from_schema, targets);
            }
        }
        _ => {}
    }
}

/// Reference targets participating in exact-one matching across the whole
/// published-schema graph, grouped by schema file. Both base and current
/// copies are inputs so an edit cannot escape the rule by moving a reference.
fn sensitive_schema_ref_targets(
    versions: &[&BTreeMap<String, Value>],
) -> BTreeMap<String, BTreeSet<String>> {
    let mut sensitive = BTreeSet::new();
    for version in versions {
        for (schema_path, schema) in *version {
            collect_one_of_schema_ref_targets(schema, false, schema_path, &mut sensitive);
        }
    }
    loop {
        let mut added = false;
        let current: Vec<(String, String)> = sensitive.iter().cloned().collect();
        for version in versions {
            for (schema_path, pointer) in &current {
                let Some(schema) = version.get(schema_path) else {
                    continue;
                };
                let Some(target) = resolve_pointer(schema, pointer) else {
                    continue;
                };
                let mut nested = BTreeSet::new();
                collect_schema_ref_targets(target, schema_path, &mut nested);
                for nested_target in nested {
                    added |= sensitive.insert(nested_target);
                }
            }
        }
        if !added {
            break;
        }
    }
    let mut grouped: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (schema_path, pointer) in sensitive {
        grouped.entry(schema_path).or_default().insert(pointer);
    }
    grouped
}

fn collect_local_ref_targets(value: &Value, targets: &mut BTreeSet<String>) {
    match value {
        Value::Object(map) => {
            if let Some(reference) = map.get("$ref").and_then(Value::as_str)
                && let Some(target) = local_ref_target(reference)
            {
                targets.insert(target);
            }
            for child in map.values() {
                collect_local_ref_targets(child, targets);
            }
        }
        Value::Array(items) => {
            for child in items {
                collect_local_ref_targets(child, targets);
            }
        }
        _ => {}
    }
}

fn collect_one_of_ref_targets(value: &Value, in_one_of: bool, targets: &mut BTreeSet<String>) {
    match value {
        Value::Object(map) => {
            if in_one_of
                && let Some(reference) = map.get("$ref").and_then(Value::as_str)
                && let Some(target) = local_ref_target(reference)
            {
                targets.insert(target);
            }
            for (key, child) in map {
                if key == "oneOf"
                    && let Some(arms) = child.as_array()
                {
                    for arm in arms {
                        collect_one_of_ref_targets(arm, true, targets);
                    }
                } else {
                    collect_one_of_ref_targets(child, in_one_of, targets);
                }
            }
        }
        Value::Array(items) => {
            for child in items {
                collect_one_of_ref_targets(child, in_one_of, targets);
            }
        }
        _ => {}
    }
}

fn resolve_pointer<'a>(schema: &'a Value, path: &str) -> Option<&'a Value> {
    if path == "#" {
        return Some(schema);
    }
    let mut current = schema;
    for encoded in path.strip_prefix("#/")?.split('/') {
        let segment = unescape_pointer_segment(encoded);
        current = match current {
            Value::Object(map) => map.get(&segment)?,
            Value::Array(items) => items.get(segment.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(current)
}

/// Local reference targets whose meaning participates in exactly-one
/// `oneOf` matching. The transitive walk is conservative: a reference from a
/// sensitive target makes its own target sensitive too.
fn sensitive_one_of_ref_paths(old: &Value, new: &Value) -> BTreeSet<String> {
    let mut sensitive = BTreeSet::new();
    for schema in [old, new] {
        collect_one_of_ref_targets(schema, false, &mut sensitive);
    }
    loop {
        let mut added = false;
        let current: Vec<String> = sensitive.iter().cloned().collect();
        for schema in [old, new] {
            for path in &current {
                let Some(target) = resolve_pointer(schema, path) else {
                    continue;
                };
                let mut nested = BTreeSet::new();
                collect_local_ref_targets(target, &mut nested);
                for nested_path in nested {
                    added |= sensitive.insert(nested_path);
                }
            }
        }
        if !added {
            return sensitive;
        }
    }
}

struct ComparisonContext {
    /// Canonical local JSON-pointer paths referenced from a `oneOf`
    /// alternative, directly or through other referenced schemas.
    sensitive_paths: BTreeSet<String>,
}

#[cfg(test)]
fn compare(old: &Value, new: &Value, path: &str, out: &mut Vec<String>) {
    compare_with_sensitive_paths(old, new, path, out, &BTreeSet::new());
}

fn compare_with_sensitive_paths(
    old: &Value,
    new: &Value,
    path: &str,
    out: &mut Vec<String>,
    additional_sensitive_paths: &BTreeSet<String>,
) {
    let mut sensitive_paths = sensitive_one_of_ref_paths(old, new);
    sensitive_paths.extend(additional_sensitive_paths.iter().cloned());
    let context = ComparisonContext { sensitive_paths };
    compare_in_context(old, new, path, out, false, &context);
}

fn compare_in_context(
    old: &Value,
    new: &Value,
    path: &str,
    out: &mut Vec<String>,
    in_one_of: bool,
    context: &ComparisonContext,
) {
    let in_one_of = in_one_of || context.sensitive_paths.contains(path);
    // Boolean schemas: `true` accepts everything, `false` nothing.
    match (old, new) {
        (Value::Bool(true), _) | (_, Value::Bool(true)) if old != new => {
            if *new == Value::Bool(true) {
                return;
            }
            out.push(format!("{path}: schema narrowed from `true`"));
            return;
        }
        (Value::Object(_), Value::Object(_)) => {}
        _ if old == new => return,
        _ => {
            out.push(format!("{path}: schema shape changed"));
            return;
        }
    }
    // Inside a `oneOf`, even an ordinary widening may overlap a sibling and
    // make a value that used to match exactly one arm match two. Without a
    // disjointness proof, only annotation-only edits are safe there. The same
    // rule is applied at local-reference targets reachable from `oneOf`.
    if in_one_of && strip_annotations(old) != strip_annotations(new) {
        out.push(format!(
            "{path}: schema changed inside oneOf; overlap with sibling alternatives cannot be ruled out"
        ));
        return;
    }
    if !in_one_of && adds_any_of_alternatives(old, new) {
        return;
    }
    let (Some(old), Some(new)) = (old.as_object(), new.as_object()) else {
        return;
    };

    // type: narrowing the accepted set, or adding a type constraint.
    match (old.get("type"), new.get("type")) {
        (Some(o), Some(n)) => {
            let removed: Vec<_> = type_set(o).difference(&type_set(n)).cloned().collect();
            let widened_int = type_set(o).contains("integer")
                && type_set(n).contains("number")
                && removed == ["integer"];
            if !removed.is_empty() && !widened_int {
                out.push(format!("{path}: type no longer accepts {removed:?}"));
            }
        }
        (None, Some(_)) => out.push(format!("{path}: type constraint added")),
        _ => {}
    }

    // enum / const.
    match (old.get("enum"), new.get("enum")) {
        (Some(Value::Array(o)), Some(Value::Array(n))) => {
            for value in o.iter().filter(|value| !n.contains(value)) {
                out.push(format!("{path}: enum value {value} removed"));
            }
        }
        // `const: c` widening to an `enum` that still contains `c` is fine.
        (None, Some(Value::Array(n))) if old.get("const").is_some_and(|c| n.contains(c)) => {}
        (None, Some(_)) => out.push(format!("{path}: enum constraint added")),
        _ => {}
    }
    match (old.get("const"), new.get("const")) {
        // The top-level version pin itself is the sanctioned change signal.
        (Some(o), Some(n)) if o != n && path != "#/properties/schema_version" => {
            out.push(format!("{path}: const changed from {o} to {n}"));
        }
        (None, Some(_)) => out.push(format!("{path}: const constraint added")),
        _ => {}
    }

    // required: any newly required name breaks existing producers' readers.
    let required = |map: &serde_json::Map<String, Value>| -> BTreeSet<String> {
        map.get("required")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    };
    for name in required(new).difference(&required(old)) {
        out.push(format!("{path}: `{name}` is newly required"));
    }

    // properties: removal breaks readers; common ones recurse.
    if let Some(old_props) = old.get("properties").and_then(Value::as_object) {
        let new_props = new.get("properties").and_then(Value::as_object);
        for (name, old_schema) in old_props {
            match new_props.and_then(|props| props.get(name)) {
                Some(new_schema) => compare_in_context(
                    old_schema,
                    new_schema,
                    &format!("{path}/properties/{}", escape_pointer_segment(name)),
                    out,
                    in_one_of,
                    context,
                ),
                None => out.push(format!("{path}: property `{name}` removed")),
            }
        }
    }
    // additionalProperties: closing it, or constraining extras that used to
    // be accepted, narrows the schema.
    let old_extra = old.get("additionalProperties");
    let new_extra = new.get("additionalProperties");
    match (old_extra, new_extra) {
        (_, Some(Value::Bool(false))) if old_extra != Some(&Value::Bool(false)) => {
            out.push(format!("{path}: additionalProperties closed"));
        }
        (Some(o), Some(n)) if o.is_object() && n.is_object() => {
            compare_in_context(
                o,
                n,
                &format!("{path}/additionalProperties"),
                out,
                in_one_of,
                context,
            );
        }
        _ if accepts_everything(old_extra) && !accepts_everything(new_extra) => {
            out.push(format!("{path}: additionalProperties constrained"));
        }
        _ => {}
    }
    // A property added to an object whose extras were accepted constrains
    // values existing documents may already carry under that name.
    if old_extra != Some(&Value::Bool(false))
        && let Some(new_props) = new.get("properties").and_then(Value::as_object)
    {
        let old_props = old.get("properties").and_then(Value::as_object);
        for (name, new_schema) in new_props {
            if old_props.is_some_and(|props| props.contains_key(name)) {
                continue;
            }
            match old_extra {
                Some(extra @ Value::Object(_)) if !accepts_everything(Some(extra)) => {
                    compare_in_context(
                        extra,
                        new_schema,
                        &format!(
                            "{path}/properties/{}",
                            escape_pointer_segment(name)
                        ),
                        out,
                        in_one_of,
                        context,
                    )
                }
                _ if accepts_everything(Some(new_schema)) => {}
                _ => out.push(format!(
                    "{path}: property `{name}` added with constraints to an object that accepted extra properties"
                )),
            }
        }
    }

    // items.
    match (old.get("items"), new.get("items")) {
        (Some(o), Some(n)) => {
            compare_in_context(o, n, &format!("{path}/items"), out, in_one_of, context)
        }
        (None, Some(_)) => out.push(format!("{path}: items constraint added")),
        _ => {}
    }

    // Numeric/size bounds: tightening breaks, loosening does not.
    for key in [
        "minimum",
        "exclusiveMinimum",
        "minLength",
        "minItems",
        "minProperties",
    ] {
        match (number(old.get(key)), number(new.get(key))) {
            (Some(o), Some(n)) if n > o => out.push(format!("{path}: {key} raised {o} -> {n}")),
            (None, Some(n)) => out.push(format!("{path}: {key} {n} added")),
            _ => {}
        }
    }
    for key in [
        "maximum",
        "exclusiveMaximum",
        "maxLength",
        "maxItems",
        "maxProperties",
    ] {
        match (number(old.get(key)), number(new.get(key))) {
            (Some(o), Some(n)) if n < o => out.push(format!("{path}: {key} lowered {o} -> {n}")),
            (None, Some(n)) => out.push(format!("{path}: {key} {n} added")),
            _ => {}
        }
    }
    // pattern: removal widens; a new or different pattern may narrow.
    match (old.get("pattern"), new.get("pattern")) {
        (Some(o), Some(n)) if o != n => out.push(format!("{path}: pattern changed")),
        (None, Some(_)) => out.push(format!("{path}: pattern added")),
        _ => {}
    }
    if old.get("uniqueItems") != Some(&Value::Bool(true))
        && new.get("uniqueItems") == Some(&Value::Bool(true))
    {
        out.push(format!("{path}: uniqueItems added"));
    }

    // Combinators: fewer alternatives or more conjuncts narrow the schema.
    for key in ["anyOf", "oneOf"] {
        if let (Some(Value::Array(o)), Some(Value::Array(n))) = (old.get(key), new.get(key)) {
            if n.len() < o.len() {
                out.push(format!(
                    "{path}: {key} lost {} alternative(s)",
                    o.len() - n.len()
                ));
            }
            // `oneOf` needs exactly one match: a new branch that overlaps an
            // existing one rejects values that used to match once.
            if key == "oneOf" && n.len() > o.len() {
                out.push(format!(
                    "{path}: oneOf gained {} alternative(s), which may overlap existing ones",
                    n.len() - o.len()
                ));
            }
            for (index, (o, n)) in o.iter().zip(n).enumerate() {
                compare_in_context(
                    o,
                    n,
                    &format!("{path}/{key}/{index}"),
                    out,
                    in_one_of || key == "oneOf",
                    context,
                );
            }
        } else if old.get(key).is_none()
            && let Some(alternatives) = new.get(key)
        {
            // Widening an existing oneOf arm could overlap another arm. This
            // implication is only a proof for the document root.
            let covered = path == "#"
                && key == "anyOf"
                && alternatives.as_array().is_some_and(|branches| {
                    let mut retained = false;
                    for branch in branches {
                        if repeats_scalar_properties(old, branch) {
                            retained = true;
                        } else if !supported_additive_arm(branch, 32) {
                            return false;
                        }
                    }
                    retained
                });
            if !covered {
                out.push(format!("{path}: {key} constraint added"));
            }
        }
    }
    if let (Some(Value::Array(o)), Some(Value::Array(n))) = (old.get("allOf"), new.get("allOf")) {
        if n.len() > o.len() {
            out.push(format!(
                "{path}: allOf gained {} conjunct(s)",
                n.len() - o.len()
            ));
        }
        for (index, (o, n)) in o.iter().zip(n).enumerate() {
            compare_in_context(
                o,
                n,
                &format!("{path}/allOf/{index}"),
                out,
                in_one_of,
                context,
            );
        }
    } else if old.get("allOf").is_none() && new.get("allOf").is_some() {
        out.push(format!("{path}: allOf constraint added"));
    }

    // Named definitions: removal breaks `$ref`s from consumer copies.
    for key in ["$defs", "definitions"] {
        if let Some(old_defs) = old.get(key).and_then(Value::as_object) {
            let new_defs = new.get(key).and_then(Value::as_object);
            for (name, old_schema) in old_defs {
                match new_defs.and_then(|defs| defs.get(name)) {
                    Some(new_schema) => compare_in_context(
                        old_schema,
                        new_schema,
                        &format!("{path}/{key}/{}", escape_pointer_segment(name)),
                        out,
                        in_one_of,
                        context,
                    ),
                    None => out.push(format!("{path}: definition `{name}` removed")),
                }
            }
        }
    }

    // Everything else is compared verbatim; unknown keywords fail closed.
    const HANDLED: &[&str] = &[
        "type",
        "enum",
        "const",
        "required",
        "properties",
        "additionalProperties",
        "items",
        "minimum",
        "exclusiveMinimum",
        "minLength",
        "minItems",
        "minProperties",
        "maximum",
        "exclusiveMaximum",
        "maxLength",
        "maxItems",
        "maxProperties",
        "uniqueItems",
        "pattern",
        "anyOf",
        "oneOf",
        "allOf",
        "$defs",
        "definitions",
    ];
    for (key, old_value) in old {
        if HANDLED.contains(&key.as_str()) || ANNOTATIONS.contains(&key.as_str()) {
            continue;
        }
        if new
            .get(key)
            .map(|new_value| strip_keyword_annotations(key, new_value))
            != Some(strip_keyword_annotations(key, old_value))
        {
            out.push(format!("{path}: `{key}` changed or removed"));
        }
    }
    for (key, new_value) in new {
        if HANDLED.contains(&key.as_str())
            || ANNOTATIONS.contains(&key.as_str())
            || old.contains_key(key)
        {
            continue;
        }
        out.push(format!("{path}: `{key}` constraint added ({new_value})"));
    }
}

/// Resolve the comparison base: the merge base with `origin/main`, or `None`
/// when no such ref exists (shallow or detached checkouts).
fn base_rev(root: &Path) -> Option<String> {
    for candidate in ["origin/main", "main"] {
        let args = [
            "merge-base".to_string(),
            "HEAD".to_string(),
            candidate.to_string(),
        ];
        if let Ok(output) = crate::run::capture_output_in_dir("git", &args, root, "git merge-base")
            && output.status.success()
        {
            let rev = output.stdout.trim().to_string();
            if !rev.is_empty() {
                return Some(rev);
            }
        }
    }
    None
}

/// Check every published schema against the merge base.
///
/// Returns `(violations, summary)`. A missing base is reported in the summary
/// as not established rather than as a pass.
pub(crate) fn check(root: &Path, published: &[String]) -> (Vec<String>, String) {
    let Some(rev) = base_rev(root) else {
        // Locally a shallow checkout is reported, not failed; in CI a gate
        // that silently stops comparing is a false pass.
        let note =
            "schema compatibility not established (no merge base with origin/main)".to_string();
        if std::env::var_os("CI").is_some() {
            return (
                vec![format!("{note}; fetch origin/main with history in CI")],
                note,
            );
        }
        return (Vec::new(), note);
    };
    let git = |args: &[&str], what: &str| {
        let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
        crate::run::capture_output_in_dir("git", &args, root, what)
            .ok()
            .filter(|output| output.status.success())
            .map(|output| output.stdout)
    };
    let Some(listing) = git(
        &["ls-tree", "-r", "--name-only", &rev, "--", "schemas"],
        "git ls-tree",
    ) else {
        return (
            vec![format!(
                "schema compatibility: could not list schemas at {rev}"
            )],
            "schema compatibility not established (base listing failed)".to_string(),
        );
    };
    let base_schemas: BTreeSet<&str> = listing
        .lines()
        .filter(|path| path.ends_with(".json"))
        .collect();
    let mut base_schema_values = BTreeMap::new();
    let mut current_schema_values = BTreeMap::new();
    for rel in published {
        if base_schemas.contains(rel.as_str())
            && let Some(base_text) = git(&["show", &format!("{rev}:{rel}")], "git show")
            && let Ok(schema) = serde_json::from_str::<Value>(&base_text)
        {
            base_schema_values.insert(rel.clone(), schema);
        }
        if let Ok(text) = std::fs::read_to_string(root.join(rel))
            && let Ok(schema) = serde_json::from_str::<Value>(&text)
        {
            current_schema_values.insert(rel.clone(), schema);
        }
    }
    let sensitive_schema_paths =
        sensitive_schema_ref_targets(&[&base_schema_values, &current_schema_values]);
    let empty_sensitive_paths = BTreeSet::new();
    let mut violations = Vec::new();
    for removed in base_schemas
        .iter()
        .filter(|path| !published.iter().any(|current| current == *path))
    {
        violations.push(format!(
            "{removed}: published schema removed or renamed; consumers that vendor it break"
        ));
    }
    let (mut compared, mut added, mut bumped) = (0usize, 0usize, 0usize);
    for rel in published {
        if !base_schemas.contains(rel.as_str()) {
            added += 1; // new schema: nothing to be compatible with
            continue;
        }
        let Some(base_text) = git(&["show", &format!("{rev}:{rel}")], "git show") else {
            violations.push(format!("{rel}: could not read base copy at {rev}"));
            continue;
        };
        let (Ok(old), Ok(new)) = (
            serde_json::from_str::<Value>(&base_text),
            std::fs::read_to_string(root.join(rel))
                .map_err(|e| e.to_string())
                .and_then(|text| serde_json::from_str::<Value>(&text).map_err(|e| e.to_string())),
        ) else {
            violations.push(format!("{rel}: base or current copy is not valid JSON"));
            continue;
        };
        compared += 1;
        let sensitive_paths = sensitive_schema_paths
            .get(rel)
            .unwrap_or(&empty_sensitive_paths);
        match assess_with_version_key_and_sensitive_paths(
            &old,
            &new,
            version_key(rel),
            sensitive_paths,
        ) {
            Compat::Compatible {
                bumped: true,
                breaking,
            } if breaking > 0 => bumped += 1,
            Compat::Compatible { .. } => {}
            Compat::Violations(found) => {
                for line in found {
                    violations.push(format!(
                        "{rel}: breaking schema change without a schema_version bump: {line}"
                    ));
                }
            }
        }
    }
    let head = git(&["rev-parse", "HEAD"], "git rev-parse").unwrap_or_default();
    let scope = if head.trim() == rev {
        " (merge base is HEAD: only uncommitted edits are compared)"
    } else {
        ""
    };
    (
        violations,
        format!(
            "schema compatibility: compared {compared} published schema(s) with merge base {}{scope}, {added} new, {bumped} breaking change(s) accepted by version bump",
            &rev[..rev.len().min(12)]
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn base() -> Value {
        json!({
            "type": "object",
            "required": ["schema_version", "a"],
            "properties": {
                "schema_version": {"const": "0.1"},
                "a": {"type": "string", "enum": ["x", "y"]},
                "b": {"type": "array", "items": {"type": "integer"}, "maxItems": 5}
            },
            "additionalProperties": true
        })
    }

    fn edited(f: impl FnOnce(&mut Value)) -> Value {
        let mut value = base();
        f(&mut value);
        value
    }

    fn violations(new: Value) -> Vec<String> {
        match assess(&base(), &new) {
            Compat::Violations(found) => found,
            _ => Vec::new(),
        }
    }

    #[test]
    fn identical_and_annotation_only_edits_are_compatible() {
        assert!(matches!(
            assess(&base(), &base()),
            Compat::Compatible { breaking: 0, .. }
        ));
        let doc = edited(|v| v["properties"]["a"]["description"] = json!("new words"));
        assert!(matches!(
            assess(&base(), &doc),
            Compat::Compatible { breaking: 0, .. }
        ));
    }

    #[test]
    fn widening_edits_are_compatible() {
        let wider = edited(|v| {
            v["properties"]["a"]["enum"] = json!(["x", "y", "z"]);
            v["properties"]["b"]["maxItems"] = json!(9);
            v["properties"]["c"] = json!({"description": "unconstrained"});
            v["properties"]["a"]["type"] = json!(["string", "null"]);
        });
        assert!(matches!(
            assess(&base(), &wider),
            Compat::Compatible { breaking: 0, .. }
        ));
    }

    /// Inventory the schema positions across the draft-07 and 2020-12 inputs
    /// this compatibility gate accepts. Array-form `dependencies` and
    /// `dependentRequired` are property-name data, not schemas.
    #[test]
    fn reference_scan_covers_draft_schema_positions() -> Result<(), String> {
        let reference = json!({"$ref":"#/definitions/missing"});
        for keyword in [
            "items",
            "additionalItems",
            "contains",
            "additionalProperties",
            "unevaluatedItems",
            "unevaluatedProperties",
            "propertyNames",
            "if",
            "then",
            "else",
            "not",
            "contentSchema",
        ] {
            let schema = json!({keyword: reference.clone()});
            if !contains_reference(&schema) {
                return Err(format!("reference scan missed schema keyword {keyword}"));
            }
        }
        for keyword in ["allOf", "anyOf", "oneOf", "prefixItems"] {
            let schema = json!({keyword: [reference.clone()]});
            if !contains_reference(&schema) {
                return Err(format!(
                    "reference scan missed schema-list keyword {keyword}"
                ));
            }
        }
        for keyword in [
            "$defs",
            "definitions",
            "properties",
            "patternProperties",
            "dependentSchemas",
            "dependencies",
        ] {
            let schema = json!({keyword: {"x": reference.clone()}});
            if !contains_reference(&schema) {
                return Err(format!(
                    "reference scan missed schema-map keyword {keyword}"
                ));
            }
        }
        let draft07_items = json!({"items":[reference]});
        if !contains_reference(&draft07_items) {
            return Err("reference scan missed draft-07 array-form items".into());
        }

        for data in [
            json!({"const":{"$ref":"instance data"}}),
            json!({"enum":[{"$ref":"instance data"}]}),
            json!({"default":{"$ref":"instance data"}}),
            json!({"examples":[{"$ref":"instance data"}]}),
            json!({"properties":{"$ref":{"type":"string"}}}),
            json!({"dependencies":{"x":["$ref"]}}),
            json!({"dependentRequired":{"x":["$ref"]}}),
        ] {
            if contains_reference(&data) {
                return Err(format!(
                    "reference scan treated instance data as a schema: {data}"
                ));
            }
        }
        Ok(())
    }

    /// Property, pattern and definition names are data even when the name is
    /// itself an annotation keyword. This inventories every draft-07/2020-12
    /// keyword whose object keys are such names so annotation stripping cannot
    /// erase a schema position or dependency before comparison.
    #[test]
    fn annotation_strip_preserves_data_name_keys() -> Result<(), String> {
        for keyword in [
            "$defs",
            "definitions",
            "properties",
            "patternProperties",
            "dependentSchemas",
        ] {
            let schema = json!({keyword: {"description": {"type": "string"}}});
            let stripped = strip_annotations(&schema);
            if stripped
                .get(keyword)
                .and_then(Value::as_object)
                .and_then(|names| names.get("description"))
                != Some(&json!({"type":"string"}))
            {
                return Err(format!(
                    "annotation stripping changed a data-name key under {keyword}: {stripped}"
                ));
            }
        }

        for keyword in ["dependencies", "dependentRequired"] {
            let schema = json!({keyword: {"description": ["x"]}});
            let stripped = strip_annotations(&schema);
            if stripped
                .get(keyword)
                .and_then(Value::as_object)
                .and_then(|names| names.get("description"))
                != Some(&json!(["x"]))
            {
                return Err(format!(
                    "annotation stripping changed property-name data under {keyword}: {stripped}"
                ));
            }
        }

        let schema = json!({"dependencies": {"description": {"type": "object"}}});
        let stripped = strip_annotations(&schema);
        if stripped.pointer("/dependencies/description/type") != Some(&json!("object")) {
            return Err(format!(
                "annotation stripping changed a draft-07 dependency schema name: {stripped}"
            ));
        }

        // The nested schema's own annotation still is wording, while its
        // property-name key in the dependency map is data.
        let schema = json!({"dependentSchemas": {"description": {
            "description": "wording", "type": "object"
        }}});
        let stripped = strip_annotations(&schema);
        if stripped.pointer("/dependentSchemas/description") != Some(&json!({"type":"object"})) {
            return Err(format!(
                "annotation stripping did not distinguish dependency names from annotations: {stripped}"
            ));
        }
        Ok(())
    }

    /// Changes hidden behind annotation-shaped dependency names are real
    /// compatibility edits, not wording-only edits.
    #[test]
    fn dependency_property_name_edits_are_not_annotation_only() -> Result<(), String> {
        for (old, new) in [
            (
                json!({"dependencies": {"description": {}}}),
                json!({"dependencies": {"description": {"required": ["x"]}}}),
            ),
            (
                json!({"dependentSchemas": {"description": {}}}),
                json!({"dependentSchemas": {"description": {"required": ["x"]}}}),
            ),
            (
                json!({"dependentRequired": {"description": ["x"]}}),
                json!({"dependentRequired": {"description": ["x", "y"]}}),
            ),
        ] {
            if !matches!(assess(&old, &new), Compat::Violations(_)) {
                return Err(format!(
                    "dependency property-name narrowing was treated as compatible: {old} -> {new}"
                ));
            }
        }

        // Internal validator control for the 2020-12 form: the instance is
        // valid before the added dependent requirement and invalid after it.
        let old = json!({"dependentRequired": {"description": ["x"]}});
        let new = json!({"dependentRequired": {"description": ["x", "y"]}});
        let instance = json!({"description": "present", "x": 1});
        if !validation_errors(&old, &instance).is_empty() {
            return Err("dependentRequired control instance was not valid before the edit".into());
        }
        if validation_errors(&new, &instance).is_empty() {
            return Err("dependentRequired control instance remained valid after the edit".into());
        }
        Ok(())
    }

    /// `$schema` selects the dialect that gives the other keywords meaning;
    /// like `$id`, it is an identifier rather than wording-only annotation.
    #[test]
    fn schema_dialect_identifier_changes_are_not_annotation_only() {
        let old = json!({"$schema":"http://json-schema.org/draft-07/schema#"});
        let new = json!({"$schema":"https://json-schema.org/draft/2020-12/schema"});
        assert!(
            matches!(assess(&old, &new), Compat::Violations(_)),
            "{:?}",
            assess(&old, &new)
        );
    }

    /// Unknown keywords are already fail-closed. Their object keys may be
    /// extension-defined data names, so annotation stripping must not erase
    /// them before the verbatim comparison.
    #[test]
    fn unknown_keyword_object_keys_are_opaque_data() {
        let old = json!({"x-extension": {"description": {}}});
        let new = json!({"x-extension": {"description": {"required": ["x"]}}});
        assert!(
            matches!(assess(&old, &new), Compat::Violations(_)),
            "{:?}",
            assess(&old, &new)
        );
    }

    /// A retained arm does not prove a new `anyOf` sibling safe when that
    /// sibling contains a reference: resolution can fail before the retained
    /// arm is reached, so the checker fails closed instead.
    #[test]
    fn any_of_widening_rejects_reference_in_added_arm() -> Result<(), String> {
        let old = json!({"type":"string"});
        let new = json!({"anyOf":[{"type":"string"},{"$ref":"#/$defs/missing"}]});
        if !matches!(assess(&old, &new), Compat::Violations(_)) {
            return Err(format!(
                "dangling reference alternative was accepted: {:?}",
                assess(&old, &new)
            ));
        }
        let instance = json!("still valid through the retained arm");
        if !validation_errors(&old, &instance).is_empty() {
            return Err("counterexample instance was not valid before the edit".into());
        }
        if validation_errors(&new, &instance).is_empty() {
            return Err("the validator accepted the schema despite the dangling reference".into());
        }

        for added_arm in [
            json!({"properties":{"x":{"$ref":"#/$defs/missing"}}}),
            json!({"contentSchema":{"$ref":"#/$defs/missing"}}),
            json!({"dependencies":{"x":{"$ref":"#/$defs/missing"}}}),
            json!({"dependencies":{"description":{"$ref":"#/$defs/missing"}}}),
            json!({"dependentSchemas":{"description":{"$ref":"#/$defs/missing"}}}),
        ] {
            let nested = json!({"anyOf":[{"type":"string"},added_arm]});
            if !matches!(assess(&old, &nested), Compat::Violations(_)) {
                return Err(format!(
                    "nested reference alternative was accepted: {nested}"
                ));
            }
        }

        // `$ref`-shaped data is not a reference when it is instance payload
        // or a property name, so those alternatives remain widening proof.
        let object = json!({"type":"object"});
        for arm in [
            json!({"const":{"$ref":"instance data, not a schema"}}),
            json!({"properties":{"$ref":{"type":"string"}}}),
            json!({"dependencies":{"x":["$ref"]}}),
            json!({"dependencies":{"x":false}}),
            json!({"dependencies":{"description":["$ref"]}}),
            json!({"dependencies":{"description":false}}),
            json!({"dependentRequired":{"description":["$ref"]}}),
        ] {
            let candidate = json!({"anyOf":[object.clone(),arm]});
            if !matches!(
                assess(&object, &candidate),
                Compat::Compatible { breaking: 0, .. }
            ) {
                return Err(format!(
                    "reference-shaped instance data was treated as a schema reference: {candidate}"
                ));
            }
        }
        Ok(())
    }

    /// A row that may also be written as an index still accepts the row.
    #[test]
    fn an_alternative_beside_the_old_schema_is_a_widening() {
        let row = json!({"$ref": "#/$defs/row"});
        let index = json!({"type": "integer", "minimum": 0});
        let array = |items: Value| json!({"type": "array", "items": items});
        let compare = |old: &Value, new: Value| {
            let mut out = Vec::new();
            super::compare(&array(old.clone()), &array(new), "#", &mut out);
            out
        };
        let either = json!({"anyOf": [row, index], "description": "a row or its index"});
        assert_eq!(compare(&row, either), Vec::<String>::new());
        for narrowed in [
            // The old schema is not among the alternatives.
            json!({"anyOf": [index, {"$ref": "#/$defs/other"}]}),
            json!({"anyOf": [{"$ref": "#/$defs/row", "maxProperties": 2}, index]}),
            // A second keyword still applies to every document.
            json!({"anyOf": [row, index], "maxProperties": 2}),
            // A document that matches two alternatives is refused.
            json!({"oneOf": [row, index]}),
            json!({"allOf": [row, index]}),
        ] {
            assert!(!compare(&row, narrowed.clone()).is_empty(), "{narrowed}");
        }

        // `const` and `enum` payloads are instance data. Their object keys are
        // not schema annotations, so changing them does not retain the old arm.
        for (old, narrowed) in [
            (
                json!({"const": {"description": "old"}}),
                json!({"anyOf": [{"const": {"description": "new"}}, {"type": "integer"}]}),
            ),
            (
                json!({"enum": [{"description": "old"}]}),
                json!({"anyOf": [{"enum": [{"description": "new"}]}, {"type": "integer"}]}),
            ),
        ] {
            assert!(!compare(&old, narrowed.clone()).is_empty(), "{narrowed}");
        }

        // Inside an enclosing `oneOf`, even a retained arm cannot prove the
        // edit safe: a widened arm may overlap a sibling and make a formerly
        // valid value match two alternatives.
        let row = json!({"$ref": "#/$defs/row"});
        let index = json!({"type": "integer", "minimum": 0});
        let enclosed_old = json!({"oneOf": [row.clone(), index.clone()]});
        let enclosed_new = json!({"oneOf": [
            {"anyOf": [row, {"type": "integer", "minimum": 0}]},
            index
        ]});
        let mut out = Vec::new();
        super::compare(&enclosed_old, &enclosed_new, "#", &mut out);
        assert!(!out.is_empty(), "overlapping oneOf widening accepted");
    }

    #[test]
    fn added_any_of_preserves_a_repeated_scalar_guard_only() -> Result<(), String> {
        let old = json!({"type":"object","properties":{"root":{"type":"string","minLength":1},
            "other":{"type":"integer"}}});
        let guard = json!({"properties":{"root":{"type":"string","minLength":1}}});
        let refusal = json!({"required":["status","error"]});
        let mut widened = old.clone();
        widened["properties"]["root"] = json!({"type":"string"});
        widened["anyOf"] = json!([guard, refusal]);
        let accepted = |candidate: &Value| {
            matches!(
                assess(&old, candidate),
                Compat::Compatible { breaking: 0, .. }
            )
        };
        if !accepted(&widened) {
            return Err("old property guard rejected".into());
        }
        let closed = json!({
            "description":"closed refusal",
            "additionalProperties":false,
            "required":["status","details"],
            "properties":{
                "status":{"const":"refused"},
                "details":{"minItems":1,"maxItems":1,"items":{"properties":{"code":{"type":"string"}}}}
            }
        });
        let mut bounded = widened.clone();
        bounded["anyOf"] = json!([guard, closed]);
        if !accepted(&bounded) {
            return Err("retained guard with a well-formed closed sibling rejected".into());
        }
        for bad in [
            json!({"properties":{"root":{"minLength":2}}}),
            json!({"properties":{"root":{"type":"integer"}}}),
            json!({"properties":{"new":{"type":"string"}}}),
            json!({"properties":{"root":{"$ref":"#/$defs/root"}}}),
            json!({"properties":{"root":{"type":"string"}},"required":["root"]}),
        ] {
            let mut narrowed = widened.clone();
            narrowed["anyOf"] = json!([bad, refusal]);
            if accepted(&narrowed) {
                return Err(format!("unproven guard accepted: {bad}"));
            }
        }
        for malformed in [
            json!({"required":"status"}),
            json!({"required":["status","status"]}),
            json!({"required":[true]}),
            json!({"format":"unknown"}),
            json!({"properties":{"status":{"$ref":"#/$defs/missing"}}}),
            json!({"properties":{"details":{"items":{"type":"unknown"}}}}),
            json!({"properties":{"details":{"items":[]}}}),
            json!({"properties":[]}),
            json!({"additionalProperties":"false"}),
            json!({"not":{"$ref":"#/$defs/missing"}}),
            json!({"not":[]}),
            json!({"maxItems":-1}),
            json!({"minItems":1.5}),
            json!({"description":false}),
        ] {
            let mut candidate = widened.clone();
            candidate["anyOf"] = json!([guard, malformed]);
            if accepted(&candidate) {
                return Err(format!(
                    "invalid or unsupported alternative accepted: {malformed}"
                ));
            }
        }
        let mut exclusive = old.clone();
        exclusive["oneOf"] = json!([guard, refusal]);
        let mut sibling = widened.clone();
        sibling["properties"]["other"]["minimum"] = json!(1);
        if accepted(&exclusive) || accepted(&sibling) {
            return Err("oneOf overlap or sibling narrowing escaped the checker".into());
        }
        Ok(())
    }

    #[test]
    fn published_check_root_widening_does_not_admit_overlapping_cache_receipts()
    -> Result<(), String> {
        let mut before: Value =
            serde_json::from_str(include_str!("../../schemas/ripr/check.schema.json"))
                .map_err(|e| e.to_string())?;
        let guard = json!({"properties":{"root":{"type":"string","minLength":1}}});
        // Exercise both generations of the published file as #15842 lands.
        let obj = before.as_object_mut().ok_or("expected schema object")?;
        let alternatives = obj
            .remove("anyOf")
            .unwrap_or_else(|| json!([guard,{"required":["status","error"]}]));
        before["properties"]["root"] = json!({"type":"string","minLength":1});
        let mut after = before.clone();
        after["properties"]["root"] = json!({"type":"string"});
        after["anyOf"] = alternatives;
        if !matches!(
            assess(&before, &after),
            Compat::Compatible { breaking: 0, .. }
        ) {
            return Err("real check root widening rejected".into());
        }

        let cache = &before["properties"]["file_fact_cache"];
        let mut bad = before.clone();
        let arm = bad
            .pointer_mut("/properties/file_fact_cache/oneOf/1")
            .and_then(Value::as_object_mut)
            .ok_or("missing cache object alternative")?;
        arm.remove("type");
        arm.insert(
            "anyOf".into(),
            json!([{"properties":{"hits":{"type":"integer"}}},{"required":["status"]}]),
        );
        let mut old_errors = Vec::new();
        let mut new_errors = Vec::new();
        crate::verification_contracts::validate_value_against_schema(
            &Value::Null,
            cache,
            &before,
            "cache".into(),
            &mut old_errors,
        );
        crate::verification_contracts::validate_value_against_schema(
            &Value::Null,
            &bad["properties"]["file_fact_cache"],
            &bad,
            "cache".into(),
            &mut new_errors,
        );
        if !old_errors.is_empty()
            || new_errors.is_empty()
            || !matches!(assess(&before, &bad), Compat::Violations(_))
        {
            return Err("null cache receipt became invalid without a compatibility refusal".into());
        }
        Ok(())
    }

    fn validation_errors(schema: &Value, instance: &Value) -> Vec<String> {
        let mut errors = Vec::new();
        crate::verification_contracts::validate_value_against_schema(
            instance,
            schema,
            schema,
            "instance".into(),
            &mut errors,
        );
        errors
    }

    /// Even a pure type widening inside `oneOf` can overlap a sibling and
    /// invalidate a formerly valid instance through exactly-one matching.
    #[test]
    fn ordinary_widening_inside_one_of_fails_closed() {
        let old = json!({"oneOf":[{"type":"string"},{"type":"number"}]});
        let new = json!({"oneOf":[{"type":["string","number"]},{"type":"number"}]});
        assert!(
            matches!(assess(&old, &new), Compat::Violations(_)),
            "{:?}",
            assess(&old, &new)
        );
        let instance = json!(1);
        assert!(
            validation_errors(&old, &instance).is_empty(),
            "counterexample instance was not valid before the edit"
        );
        assert!(
            !validation_errors(&new, &instance).is_empty(),
            "counterexample instance still matched exactly one arm after the edit"
        );
    }

    /// A definition referenced from `oneOf` inherits exactly-one sensitivity:
    /// widening it through a retained `anyOf` arm can overlap the sibling arm.
    #[test]
    fn ref_indirect_one_of_widening_fails_closed() {
        let old_a = json!({
            "type":"object",
            "required":["kind"],
            "properties":{"kind":{"const":"a"}}
        });
        let sibling = json!({
            "type":"object",
            "required":["kind"],
            "properties":{"kind":{"const":"b"}}
        });
        let old = json!({
            "$defs":{"a":old_a.clone(),"sibling":sibling.clone()},
            "oneOf":[{"$ref":"#/$defs/a"},{"$ref":"#/$defs/sibling"}]
        });
        let mut new = old.clone();
        new["$defs"]["a"] = json!({"anyOf":[old_a,sibling]});
        assert!(
            matches!(assess(&old, &new), Compat::Violations(_)),
            "{:?}",
            assess(&old, &new)
        );
        let instance = json!({"kind":"b"});
        assert!(
            validation_errors(&old, &instance).is_empty(),
            "counterexample instance was not valid before the edit"
        );
        assert!(
            !validation_errors(&new, &instance).is_empty(),
            "counterexample instance still matched exactly one arm after the edit"
        );
    }

    /// Sensitivity closes through references inside the referenced schema:
    /// the `oneOf` arm reaches `inner` through `a`, so widening `inner` can
    /// still overlap the sibling arm.
    #[test]
    fn transitive_ref_indirect_one_of_widening_fails_closed() {
        let old_inner = json!({
            "type":"object",
            "required":["kind"],
            "properties":{"kind":{"const":"a"}}
        });
        let sibling = json!({
            "type":"object",
            "required":["kind"],
            "properties":{"kind":{"const":"b"}}
        });
        let old = json!({
            "$defs":{
                "a":{"$ref":"#/$defs/inner"},
                "inner":old_inner.clone(),
                "sibling":sibling.clone()
            },
            "oneOf":[{"$ref":"#/$defs/a"},{"$ref":"#/$defs/sibling"}]
        });
        let mut new = old.clone();
        new["$defs"]["inner"] = json!({"anyOf":[old_inner,sibling]});
        assert!(
            matches!(assess(&old, &new), Compat::Violations(_)),
            "{:?}",
            assess(&old, &new)
        );
        let instance = json!({"kind":"b"});
        assert!(validation_errors(&old, &instance).is_empty());
        assert!(!validation_errors(&new, &instance).is_empty());
    }

    /// A cross-file reference inside `oneOf` makes the referenced schema file
    /// exactly-one-sensitive too; otherwise its own local widening proof would
    /// miss the sibling overlap in the referring schema.
    #[test]
    fn external_ref_indirect_one_of_widening_fails_closed() {
        let consumer_path = "schemas/ripr/consumer.schema.json";
        let target_path = "schemas/ripr/target.schema.json";
        let old_a = json!({
            "type":"object",
            "required":["kind"],
            "properties":{"kind":{"const":"a"}}
        });
        let sibling = json!({
            "type":"object",
            "required":["kind"],
            "properties":{"kind":{"const":"b"}}
        });
        let target_old = json!({
            "$defs":{"a":old_a.clone(),"sibling":sibling.clone()}
        });
        let mut target_new = target_old.clone();
        target_new["$defs"]["a"] = json!({"anyOf":[old_a.clone(),sibling.clone()]});
        let consumer = json!({
            "oneOf":[
                {"$ref":"target.schema.json#/$defs/a"},
                {"$ref":"target.schema.json#/$defs/sibling"}
            ]
        });
        let mut version = BTreeMap::new();
        version.insert(consumer_path.to_string(), consumer);
        version.insert(target_path.to_string(), target_old.clone());
        let sensitive = sensitive_schema_ref_targets(&[&version]);
        let sensitive_paths = sensitive.get(target_path).cloned().unwrap_or_default();
        assert!(
            sensitive_paths.contains("#/$defs/a"),
            "missing external oneOf target in {sensitive:?}"
        );
        assert!(
            matches!(
                assess_with_sensitive_paths(&target_old, &target_new, &sensitive_paths),
                Compat::Violations(_)
            ),
            "{:?}",
            assess_with_sensitive_paths(&target_old, &target_new, &sensitive_paths)
        );

        let inline_old = json!({"oneOf":[old_a.clone(),sibling.clone()]});
        let inline_new = json!({
            "oneOf":[{"anyOf":[old_a,sibling.clone()]},sibling]
        });
        let instance = json!({"kind":"b"});
        assert!(validation_errors(&inline_old, &instance).is_empty());
        assert!(!validation_errors(&inline_new, &instance).is_empty());
    }

    #[test]
    fn external_ref_indirect_one_of_sensitivity_is_transitive() {
        let consumer_path = "schemas/ripr/consumer.schema.json";
        let target_path = "schemas/ripr/target.schema.json";
        let inner = json!({"type":"object","required":["kind"]});
        let target_old = json!({
            "$defs":{
                "a":{"$ref":"#/$defs/inner"},
                "inner":inner,
                "sibling":{"type":"null"}
            }
        });
        let mut target_new = target_old.clone();
        target_new["$defs"]["inner"] = json!({
            "anyOf":[{"type":"object","required":["kind"]},{"type":"null"}]
        });
        let consumer = json!({
            "oneOf":[
                {"$ref":"target.schema.json#/$defs/a"},
                {"$ref":"target.schema.json#/$defs/sibling"}
            ]
        });
        let mut version = BTreeMap::new();
        version.insert(consumer_path.to_string(), consumer);
        version.insert(target_path.to_string(), target_old.clone());
        let sensitive = sensitive_schema_ref_targets(&[&version]);
        let sensitive_paths = sensitive.get(target_path).cloned().unwrap_or_default();
        assert!(
            sensitive_paths.contains("#/$defs/inner"),
            "missing transitive external oneOf target in {sensitive:?}"
        );
        assert!(matches!(
            assess_with_sensitive_paths(&target_old, &target_new, &sensitive_paths),
            Compat::Violations(_)
        ));
    }

    /// `$id` establishes the base URI for relative references. Changing only
    /// that base can retarget an unchanged relative `oneOf` reference to an
    /// overlapping resource, so it is never an annotation-only edit.
    #[test]
    fn id_only_retargeting_of_relative_one_of_refs_fails_closed() -> Result<(), String> {
        let old = json!({
            "$id":"https://schemas.example.test/dir1/consumer.schema.json",
            "oneOf":[
                {"$ref":"target.schema.json#/$defs/a"},
                {"$ref":"target.schema.json#/$defs/sibling"}
            ]
        });
        let mut new = old.clone();
        new["$id"] = json!("https://schemas.example.test/dir2/consumer.schema.json");
        let outcome = assess(&old, &new);
        let Compat::Violations(found) = outcome else {
            return Err(format!(
                "$id-only retargeting was not reported as breaking: {outcome:?}"
            ));
        };
        assert!(
            found
                .iter()
                .any(|line| line == "#: `$id` changed or removed"),
            "missing exact `$id` failure in {found:?}"
        );

        // Model the two resource resolutions the unchanged relative reference
        // selects before and after the base-URI edit. The instance matches only
        // the sibling before, but both arms once `a` resolves to the overlapping
        // resource.
        let strict_a = json!({
            "type":"object",
            "required":["kind"],
            "properties":{"kind":{"const":"a"}}
        });
        let overlapping_a = json!({"type":"object","required":["kind"]});
        let sibling = json!({
            "type":"object",
            "required":["kind"],
            "properties":{"kind":{"const":"b"}}
        });
        let resolved_old = json!({"oneOf":[strict_a,sibling.clone()]});
        let resolved_new = json!({"oneOf":[overlapping_a,sibling]});
        let instance = json!({"kind":"b"});
        assert!(
            validation_errors(&resolved_old, &instance).is_empty(),
            "counterexample instance was not valid before retargeting"
        );
        assert!(
            !validation_errors(&resolved_new, &instance).is_empty(),
            "counterexample instance still matched exactly one arm after retargeting"
        );
        Ok(())
    }

    #[test]
    fn each_breaking_edit_is_caught_without_a_bump() {
        let cases: Vec<(&str, Value, &str)> = vec![
            (
                "enum removed",
                edited(|v| v["properties"]["a"]["enum"] = json!(["x"])),
                "enum value",
            ),
            (
                "property removed",
                edited(|v| {
                    if let Some(props) = v["properties"].as_object_mut() {
                        props.remove("b");
                    }
                }),
                "removed",
            ),
            (
                "newly required",
                edited(|v| v["required"] = json!(["schema_version", "a", "b"])),
                "newly required",
            ),
            (
                "type narrowed",
                edited(|v| v["properties"]["a"]["type"] = json!("integer")),
                "type no longer",
            ),
            (
                "bound lowered",
                edited(|v| v["properties"]["b"]["maxItems"] = json!(2)),
                "maxItems lowered",
            ),
            (
                "bound added",
                edited(|v| v["properties"]["b"]["minItems"] = json!(1)),
                "minItems",
            ),
            (
                "closed",
                edited(|v| v["additionalProperties"] = json!(false)),
                "additionalProperties closed",
            ),
            (
                "items narrowed",
                edited(|v| v["properties"]["b"]["items"]["type"] = json!("string")),
                "type no longer",
            ),
            (
                "pattern added",
                edited(|v| v["properties"]["a"]["pattern"] = json!("^x$")),
                "pattern",
            ),
        ];
        for (name, new, needle) in cases {
            let found = violations(new);
            assert!(
                found.iter().any(|line| line.contains(needle)),
                "{name}: expected `{needle}` in {found:?}"
            );
        }
    }

    #[test]
    fn review_findings_are_covered() {
        // Extras constrained, a typed property added to an open object.
        let found = violations(edited(|v| {
            v["additionalProperties"] = json!({"type": "string"})
        }));
        assert!(
            found
                .iter()
                .any(|l| l.contains("additionalProperties constrained")),
            "{found:?}"
        );
        let found = violations(edited(|v| v["properties"]["c"] = json!({"type": "string"})));
        assert!(
            found.iter().any(|l| l.contains("property `c` added")),
            "{found:?}"
        );
        // Deleting the version pin is not a bump.
        let found = violations(edited(|v| {
            v["properties"]["schema_version"] = json!({});
            v["properties"]["a"]["enum"] = json!(["x"]);
        }));
        assert!(found.iter().any(|l| l.contains("enum value")), "{found:?}");
        // Closed objects may gain typed properties; const may widen to enum;
        // a pattern may be dropped; wording inside verbatim keywords is ignored.
        let old = json!({"properties": {"k": {"const": "a", "pattern": "^a$", "not": {"description": "x", "type": "null"}}}, "additionalProperties": false});
        let new = json!({"properties": {"k": {"enum": ["a", "b"], "not": {"description": "y", "type": "null"}}, "n": {"type": "string"}}, "additionalProperties": false});
        assert!(
            matches!(assess(&old, &new), Compat::Compatible { breaking: 0, .. }),
            "{:?}",
            assess(&old, &new)
        );
        // A property literally named `description` inside a verbatim keyword
        // is data, not an annotation.
        let old = json!({"not": {"properties": {"description": {"type": "string"}}}});
        let new = json!({"not": {"properties": {"description": {"type": "integer"}}}});
        assert!(matches!(assess(&old, &new), Compat::Violations(_)));
        // Adding an overlapping oneOf branch breaks exactly-one matching;
        // an enum that excludes an unchanged const is a new constraint.
        let old = json!({"oneOf": [{"type": "string"}, {"type": "null"}]});
        let new = json!({"oneOf": [{"type": "string"}, {"type": "null"}, {"type": "string"}]});
        assert!(matches!(assess(&old, &new), Compat::Violations(_)));
        let old = json!({"const": "ripr"});
        let new = json!({"const": "ripr", "enum": ["other"]});
        assert!(matches!(assess(&old, &new), Compat::Violations(_)));
    }

    #[test]
    fn a_version_bump_accepts_breaking_edits() {
        let new = edited(|v| {
            v["properties"]["schema_version"]["const"] = json!("0.2");
            v["properties"]["a"]["enum"] = json!(["x"]);
        });
        assert_eq!(
            assess(&base(), &new),
            Compat::Compatible {
                bumped: true,
                breaking: 1
            }
        );
    }

    /// The context packet pins `version`, not `schema_version` (#5081): a
    /// changed `version` const is its sanctioned bump, and a tightening
    /// without one is still caught under that key.
    #[test]
    fn an_overridden_version_key_is_the_bump_signal() {
        assert_eq!(version_key("schemas/ripr/context.schema.json"), "version");
        assert_eq!(
            version_key("schemas/ripr/diff.schema.json"),
            "schema_version"
        );
        let keyed = |version: &str, values: Value| {
            json!({
                "type": "object",
                "required": ["version", "a"],
                "properties": {"version": {"const": version}, "a": {"enum": values}}
            })
        };
        let old = keyed("1.1", json!(["x", "y"]));
        let tightened = keyed("1.1", json!(["x"]));
        let bumped = keyed("1.2", json!(["x"]));
        assert!(matches!(
            assess_with_version_key(&old, &tightened, "version"),
            Compat::Violations(_)
        ));
        assert_eq!(
            assess_with_version_key(&old, &bumped, "version"),
            Compat::Compatible {
                bumped: true,
                breaking: 1
            }
        );
        // Read under the default key, the same bump is an unsanctioned const
        // change, so the override is what admits it.
        assert!(matches!(assess(&old, &bumped), Compat::Violations(_)));
        // A separate `schema_version` property beside the overridden pin is
        // still compared: tightening it without a bump is caught.
        let mut declared = old.clone();
        declared["properties"]["schema_version"] = json!({"type": "string"});
        let mut tightened_declared = declared.clone();
        tightened_declared["properties"]["schema_version"] = json!({"enum": ["only"]});
        assert!(matches!(
            assess_with_version_key(&declared, &tightened_declared, "version"),
            Compat::Violations(_)
        ));
    }

    #[test]
    fn nested_definition_removal_and_combinator_loss_are_caught() {
        let old = json!({"$defs": {"d": {"type": "string"}}, "anyOf": [{"type": "string"}, {"type": "null"}]});
        let new = json!({"$defs": {}, "anyOf": [{"type": "string"}]});
        let found = match assess(&old, &new) {
            Compat::Violations(found) => found,
            Compat::Compatible { .. } => Vec::new(),
        };
        assert!(!found.is_empty(), "expected violations");
        assert!(
            found.iter().any(|l| l.contains("definition `d` removed")),
            "{found:?}"
        );
        assert!(
            found.iter().any(|l| l.contains("lost 1 alternative")),
            "{found:?}"
        );
    }

    #[test]
    fn published_schemas_are_compatible_with_themselves() -> Result<(), String> {
        // Positive control on real bytes: every committed schema parses and a
        // self-comparison has no breaking edits.
        let root = crate::repo_root()?;
        let mut seen = 0;
        for entry in std::fs::read_dir(root.join("schemas/ripr")).map_err(|e| e.to_string())? {
            let path = entry.map_err(|e| e.to_string())?.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
            let value: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            assert!(matches!(
                assess(&value, &value),
                Compat::Compatible { breaking: 0, .. }
            ));
            seen += 1;
        }
        assert!(seen >= 10, "expected the published schema set, saw {seen}");
        Ok(())
    }
}
