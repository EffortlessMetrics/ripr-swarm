//! Generate additive Rust links from explicit mappings in one registered spec.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use crate::{
    spec_id_from_path, split_trace_reference, test_oracle_tests_via_syntax, visible_spec_lines,
};

#[derive(Clone, Copy)]
enum Mapping {
    Tests,
    Code,
}

// Read only portable repository paths that can round-trip through the traceability
// reader. Reject links at every component, including a symlinked source directory.
fn checked_file(path: &str) -> Result<&Path, String> {
    if path.split('/').any(|part| {
        matches!(part, "" | "." | "..")
            || !part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    }) {
        return Err(format!("invalid repository path: {path}"));
    }
    let file = Path::new(path);
    let mut component = std::path::PathBuf::new();
    for part in file {
        component.push(part);
        if component.is_symlink() {
            return Err(format!("symlink in source mapping: {path}"));
        }
    }
    let root = fs::canonicalize(".").map_err(|err| err.to_string())?;
    if !file.is_file() || !fs::canonicalize(file).is_ok_and(|resolved| resolved.starts_with(root)) {
        return Err(format!("missing source mapping file: {path}"));
    }
    Ok(file)
}

pub(super) fn fragment(id: &str) -> Result<String, String> {
    let owner = crate::trace_behavior_for_links(id)?;
    let spec = owner
        .spec
        .as_deref()
        .ok_or_else(|| format!("missing spec path for {id}"))?;
    if !spec.starts_with("docs/specs/")
        || !spec.ends_with(".md")
        || spec_id_from_path(Path::new(spec)).as_deref() != Some(id)
    {
        return Err(format!("expected {id} spec path, got {spec}"));
    }
    let text = fs::read_to_string(checked_file(spec)?).map_err(|err| format!("{spec}: {err}"))?;
    let mut tests = BTreeSet::new();
    let mut code = BTreeSet::new();
    let mut by_file: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut section = None;
    for line in visible_spec_lines(&text) {
        let trimmed = line.trim();
        if trimmed.starts_with('#') || trimmed.eq_ignore_ascii_case("Planned tests:") {
            section = match trimmed {
                "## Test Mapping" => Some(Mapping::Tests),
                "## Implementation Mapping" => Some(Mapping::Code),
                _ => None,
            };
            continue;
        }
        let Some(mapping) = section else { continue };
        let Some((reference, _)) = line.strip_prefix("- `").and_then(|s| s.split_once('`')) else {
            continue;
        };
        let (path, symbol) = split_trace_reference(reference);
        if !path.ends_with(".rs") {
            continue;
        }
        match (mapping, symbol) {
            (Mapping::Code, None) => {
                checked_file(path)?;
                if !owner.code.iter().any(|value| value == path) {
                    code.insert(path.to_owned());
                }
            }
            (Mapping::Tests, Some(name)) if !name.contains("::") => {
                by_file
                    .entry(path.to_owned())
                    .or_default()
                    .insert(name.to_owned());
            }
            _ => {}
        }
    }
    for (path, names) in by_file {
        let file = checked_file(&path)?;
        let source = fs::read_to_string(file).map_err(|err| format!("{path}: {err}"))?;
        let parsed = test_oracle_tests_via_syntax(file, &source)
            .ok_or_else(|| format!("cannot parse Rust test file: {path}"))?;
        for name in names {
            let reference = format!("{path}::{name}");
            if parsed.iter().filter(|test| test.name == name).count() != 1 {
                return Err(format!("{id} needs one test declaration for {reference}"));
            }
            if !owner.tests.contains(&reference) {
                tests.insert(reference);
            }
        }
    }
    if tests.is_empty() && code.is_empty() {
        return Ok(format!("# No new explicit Rust source links for {id}.\n"));
    }
    let mut result = format!("[[extend]]\nid = \"{id}\"\n");
    for (field, values) in [("tests", tests), ("code", code)] {
        if values.is_empty() {
            continue;
        }
        result.push_str(&format!("{field} = [\n"));
        for value in values {
            result.push_str(&format!("  \"{value}\",\n"));
        }
        result.push_str("]\n");
    }
    Ok(result)
}
