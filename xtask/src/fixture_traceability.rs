//! Derive a reviewable fixture-link fragment from the fixture owners' declarations.

use std::collections::BTreeSet;
use std::path::Path;

use crate::{
    fixture_dirs, is_spec_id, load_traceability_behaviors, normalize_path, read_text_lossy,
};

pub(super) fn declared_specs(text: &str) -> impl Iterator<Item = &str> {
    text.lines()
        .filter_map(|line| line.strip_prefix("Spec:"))
        .map(str::trim)
}

pub(super) fn fragment(spec: &str) -> Result<String, String> {
    if !is_spec_id(spec) {
        return Err(format!("expected RIPR-SPEC-NNNN, got `{spec}`"));
    }
    let (behaviors, violations) =
        load_traceability_behaviors(Path::new(".ripr/traceability.toml"))?;
    if !violations.is_empty() {
        return Err(violations.join("\n"));
    }
    let mut matching = behaviors
        .iter()
        .filter(|entry| entry.id.as_deref() == Some(spec));
    let behavior = matching
        .next()
        .ok_or_else(|| format!("no registered behavior for {spec}"))?;
    if matching.next().is_some() {
        return Err(format!("multiple behaviors declare {spec}"));
    }
    let registered: BTreeSet<_> = behavior.fixtures.iter().collect();
    let mut additions = Vec::new();
    for dir in fixture_dirs()? {
        let declaration = dir.join("SPEC.md");
        if !declaration
            .try_exists()
            .map_err(|error| format!("{}: {error}", declaration.display()))?
        {
            continue;
        }
        if !declared_specs(&read_text_lossy(&declaration)?).any(|id| id == spec) {
            continue;
        }
        let name = dir
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| format!("fixture name is not UTF-8: {}", dir.display()))?;
        if name.contains(['"', '\\']) || name.chars().any(char::is_control) {
            return Err(format!(
                "fixture name cannot be represented by the traceability reader: {name:?}"
            ));
        }
        let path = normalize_path(&dir);
        if !registered.contains(&path) {
            additions.push(format!("  \"{path}\",\n"));
        }
    }
    if additions.is_empty() {
        return Ok(format!(
            "# No unregistered fixture declarations for {spec}.\n"
        ));
    }
    Ok(format!(
        "[[extend]]\nid = \"{spec}\"\nfixtures = [\n{}]\n",
        additions.concat()
    ))
}
