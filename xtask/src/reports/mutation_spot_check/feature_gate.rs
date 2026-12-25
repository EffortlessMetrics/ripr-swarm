//! #20627: mutants in code the mutation run never compiled.
//!
//! cargo-mutants builds the crate with the features of its own `cargo test`
//! command. A mutant under `#[cfg(feature = "serde")]` with `serde` off
//! changes nothing that is built, so its result is always `MissedMutant` and
//! says nothing about the tests. [`disabled_mutants`] finds those mutants from
//! the recorded command, the package manifest and the `cfg` attributes above
//! the mutated code, and [`mark_outcomes`] / [`mark_records`] give them the
//! [`FEATURE_DISABLED`] outcome, which the benchmark does not score.
//!
//! Only a gate read as false excludes a mutant. A feature set that cannot be
//! read (no recorded command, several packages, a path or workspace
//! dev-dependency that may turn a feature on) and any other `cfg` leave the
//! recorded outcome as it is.

use super::{CANONICAL_PRECISE, Record};
use ra_ap_syntax::ast::{self, HasAttrs, HasName};
use ra_ap_syntax::{AstNode, Edition, SourceFile, SyntaxNode};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

/// The outcome of a mutant whose code the run did not compile.
pub(super) const FEATURE_DISABLED: &str = "feature_disabled";

/// Bound on nested `cfg` predicates and on the module chain above a file.
const MAX_DEPTH: usize = 32;

/// Every missed mutant whose code a disabled feature gates, by mutant name,
/// with the `cfg` predicate that gates it.
pub(super) fn disabled_mutants(
    checkout: &Path,
    mutants: &Value,
    outcomes: &Value,
) -> BTreeMap<String, String> {
    let missed: BTreeMap<&str, &Value> = outcomes
        .get("outcomes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|record| record.get("summary").and_then(Value::as_str) == Some("MissedMutant"))
        .filter_map(|record| Some((record.pointer("/scenario/Mutant/name")?.as_str()?, record)))
        .collect();
    let mut packages: BTreeMap<PathBuf, Option<toml::Table>> = BTreeMap::new();
    let mut disabled = BTreeMap::new();
    for mutant in mutants.as_array().into_iter().flatten() {
        disabled.extend(mutant_gate(checkout, mutant, &missed, &mut packages));
    }
    disabled
}

/// One mutant's name and the predicate that keeps it out of the build.
fn mutant_gate(
    checkout: &Path,
    mutant: &Value,
    missed: &BTreeMap<&str, &Value>,
    packages: &mut BTreeMap<PathBuf, Option<toml::Table>>,
) -> Option<(String, String)> {
    let name = mutant.get("name")?.as_str()?;
    let record = missed.get(name)?;
    let file = super::synthetic_diff::checkout_relative(mutant.get("file")?.as_str()?)?;
    let line = mutant.pointer("/span/start/line")?.as_u64()?;
    let directory = package_directory(checkout, &file)?;
    let package = checkout.join(&directory);
    let manifest = packages
        .entry(directory.clone())
        .or_insert_with(|| {
            fs::read_to_string(package.join("Cargo.toml"))
                .ok()?
                .parse()
                .ok()
        })
        .as_ref()?;
    let enabled = enabled_features(manifest, &recorded_arguments(record)?)?;
    let inside = file.strip_prefix(&directory).ok()?;
    let predicate = file_gate(&package, inside, Some(line), &enabled, 0)?;
    Some((name.to_string(), predicate))
}

/// `outcomes.json` with the [`FEATURE_DISABLED`] summary on each disabled
/// mutant.
pub(super) fn mark_outcomes(outcomes: &mut Value, disabled: &BTreeMap<String, String>) {
    for record in outcomes
        .get_mut("outcomes")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        let gated = record
            .pointer("/scenario/Mutant/name")
            .and_then(Value::as_str)
            .is_some_and(|name| disabled.contains_key(name));
        if gated && let Some(summary) = record.get_mut("summary") {
            *summary = json!(FEATURE_DISABLED);
        }
    }
}

/// The same outcome on the span-join records, which the calibration reads from
/// the unmarked file. A record that was to be scored is excluded.
pub(super) fn mark_records(records: &mut [Record], disabled: &BTreeMap<String, String>) {
    for record in records {
        if disabled.contains_key(&record.mutant) {
            record.outcome = FEATURE_DISABLED.to_string();
            if record.disposition == CANONICAL_PRECISE {
                record.disposition = "unscoreable_outcome".to_string();
                record.operator_token = "not_applicable";
            }
        }
    }
}

/// The report entry: how many mutants were excluded, and by which gate.
pub(super) fn summary(disabled: &BTreeMap<String, String>) -> Value {
    let mut by_gate: BTreeMap<&str, usize> = BTreeMap::new();
    for gate in disabled.values() {
        *by_gate.entry(gate).or_default() += 1;
    }
    json!({"count": disabled.len(), "by_cfg": by_gate})
}

/// The `cargo` command cargo-mutants recorded for the mutant.
fn recorded_arguments(record: &Value) -> Option<Vec<String>> {
    record
        .get("phase_results")?
        .as_array()?
        .iter()
        .find_map(|phase| phase.get("argv")?.as_array())?
        .iter()
        .map(|argument| argument.as_str().map(str::to_string))
        .collect()
}

/// The nearest directory above `file` (checkout-relative) with a manifest.
fn package_directory(checkout: &Path, file: &Path) -> Option<PathBuf> {
    file.ancestors()
        .skip(1)
        .find(|directory| checkout.join(directory).join("Cargo.toml").is_file())
        .map(Path::to_path_buf)
}

/// The package's features under `arguments`, or `None` when they are not
/// readable. `--all-features` answers `None` too: nothing is disabled.
fn enabled_features(manifest: &toml::Table, arguments: &[String]) -> Option<BTreeSet<String>> {
    let package = manifest.get("package")?.get("name")?.as_str()?;
    let mut selected = 0usize;
    let mut names: Vec<String> = Vec::new();
    let mut defaults = true;
    let mut rest = arguments.iter().map(String::as_str);
    while let Some(argument) = rest.next() {
        let (flag, value) = argument
            .split_once('=')
            .map_or((argument, None), |(flag, value)| (flag, Some(value)));
        match flag {
            "--" => break,
            "--all-features" | "--workspace" | "--all" => return None,
            "--no-default-features" => defaults = false,
            "--package" | "-p" => {
                selected += 1;
                let spec = value.or_else(|| rest.next())?;
                if spec.split('@').next() != Some(package) {
                    return None;
                }
            }
            "--features" | "-F" => {
                let list = value.or_else(|| rest.next())?;
                names.extend(
                    list.split([',', ' '])
                        .filter(|name| !name.is_empty())
                        .map(|name| {
                            name.strip_prefix(&format!("{package}/"))
                                .unwrap_or(name)
                                .to_string()
                        }),
                );
            }
            // `-Fserde` and `-pname` are not worth a reading of their own.
            _ if flag.starts_with("-F") || flag.starts_with("-p") => return None,
            _ => {}
        }
    }
    if selected > 1 || a_dev_dependency_may_enable_features(manifest) {
        return None;
    }
    if defaults {
        names.push("default".to_string());
    }
    let table = manifest.get("features").and_then(toml::Value::as_table);
    let mut enabled = BTreeSet::new();
    while let Some(name) = names.pop() {
        // `dep:x` and `x?/y` turn on no feature of this package; `x/y` turns
        // on the implicit feature of an optional dependency `x`.
        if name.starts_with("dep:") || name.contains("?/") {
            continue;
        }
        let name = name.split('/').next().unwrap_or(&name).to_string();
        if enabled.insert(name.clone())
            && let Some(members) = table.and_then(|table| table.get(&name))
        {
            for member in members.as_array()? {
                names.push(member.as_str()?.to_string());
            }
        }
    }
    Some(enabled)
}

/// Whether a dev-dependency may be this package again, or a workspace package
/// that depends on it, with a feature turned on.
fn a_dev_dependency_may_enable_features(manifest: &toml::Table) -> bool {
    let local = |table: Option<&toml::Value>| {
        table.and_then(toml::Value::as_table).is_some_and(|table| {
            table.values().any(|dependency| {
                dependency.get("path").is_some() || dependency.get("workspace").is_some()
            })
        })
    };
    ["dev-dependencies", "dev_dependencies"].iter().any(|key| {
        local(manifest.get(*key))
            || manifest
                .get("target")
                .and_then(toml::Value::as_table)
                .is_some_and(|targets| targets.values().any(|target| local(target.get(*key))))
    })
}

/// The `cfg` predicate that keeps `line` of `file` (or the whole file, with no
/// line) out of the build: on the code itself, on the file, or on every
/// module declaration that loads the file.
fn file_gate(
    package: &Path,
    file: &Path,
    line: Option<u64>,
    enabled: &BTreeSet<String>,
    depth: usize,
) -> Option<String> {
    if depth > MAX_DEPTH {
        return None;
    }
    let source = fs::read_to_string(package.join(file)).ok()?;
    let tree = SourceFile::parse(&source, Edition::CURRENT).tree();
    if let Some(gate) = attributes_gate(tree.syntax(), enabled) {
        return Some(gate);
    }
    if let Some(line) = line {
        let index = usize::try_from(line).ok()?.checked_sub(1)?;
        let start: usize = source.split_inclusive('\n').take(index).map(str::len).sum();
        let text = source.get(start..)?.lines().next()?;
        let offset = start + (text.len() - text.trim_start().len());
        let token = tree
            .syntax()
            .token_at_offset(u32::try_from(offset).ok()?.into())
            .right_biased()?;
        if let Some(gate) = token
            .parent()
            .into_iter()
            .flat_map(|node| node.ancestors())
            .find_map(|node| attributes_gate(&node, enabled))
        {
            return Some(gate);
        }
    }
    let (name, parents) = declaring_files(file)?;
    let mut gates = Vec::new();
    for parent in parents {
        let Ok(source) = fs::read_to_string(package.join(&parent)) else {
            continue;
        };
        let tree = SourceFile::parse(&source, Edition::CURRENT).tree();
        for module in tree.syntax().descendants().filter_map(ast::Module::cast) {
            if module.item_list().is_some()
                || module
                    .name()
                    .is_none_or(|declared| declared.text().trim_start_matches("r#") != name)
            {
                continue;
            }
            gates.push(
                module
                    .syntax()
                    .ancestors()
                    .find_map(|node| attributes_gate(&node, enabled))
                    .or_else(|| file_gate(package, &parent, None, enabled, depth + 1)),
            );
        }
    }
    // One ungated declaration compiles the file; none at all says nothing.
    gates
        .into_iter()
        .collect::<Option<Vec<_>>>()?
        .into_iter()
        .next()
}

/// The module name `file` holds and the files that may declare it.
fn declaring_files(file: &Path) -> Option<(String, Vec<PathBuf>)> {
    let stem = file.file_stem()?.to_str()?;
    let directory = file.parent()?;
    let (name, above) = if stem == "mod" {
        (directory.file_name()?.to_str()?, directory.parent()?)
    } else {
        (stem, directory)
    };
    if above == Path::new("src") {
        if matches!(name, "lib" | "main") {
            return None;
        }
        return Some((
            name.to_string(),
            vec![PathBuf::from("src/lib.rs"), PathBuf::from("src/main.rs")],
        ));
    }
    if !above.starts_with("src") {
        return None;
    }
    Some((
        name.to_string(),
        vec![above.with_extension("rs"), above.join("mod.rs")],
    ))
}

/// The first `cfg` on `node` that reads as false.
fn attributes_gate(node: &SyntaxNode, enabled: &BTreeSet<String>) -> Option<String> {
    ast::AnyHasAttrs::cast(node.clone())?
        .attrs()
        .find_map(|attribute| {
            let text = attribute.syntax().text().to_string();
            let text = text.trim_start_matches(['#', '!']).trim();
            let predicate = text
                .strip_prefix('[')?
                .strip_suffix(']')?
                .trim()
                .strip_prefix("cfg")?
                .trim()
                .strip_prefix('(')?
                .strip_suffix(')')?
                .trim()
                .trim_end_matches(',')
                .trim();
            (holds(predicate, enabled, 0) == Some(false)).then(|| predicate.to_string())
        })
}

/// Whether a `cfg` predicate holds under `enabled`; `None` for anything that
/// is not decided by features.
fn holds(predicate: &str, enabled: &BTreeSet<String>, depth: usize) -> Option<bool> {
    let predicate = predicate.trim();
    if depth > MAX_DEPTH {
        return None;
    }
    if let Some((key, value)) = predicate.split_once('=')
        && key.trim() == "feature"
    {
        let name = value.trim().strip_prefix('"')?.strip_suffix('"')?;
        return (!name.contains('"')).then(|| enabled.contains(name));
    }
    let (operator, list) = predicate.split_once('(')?;
    let answers: Vec<Option<bool>> = split_list(list.strip_suffix(')')?)
        .into_iter()
        .map(|item| holds(item, enabled, depth + 1))
        .collect();
    match operator.trim() {
        "not" => match answers.as_slice() {
            [Some(answer)] => Some(!answer),
            _ => None,
        },
        "all" if answers.contains(&Some(false)) => Some(false),
        "all" if answers.iter().all(|answer| *answer == Some(true)) => Some(true),
        "any" if answers.contains(&Some(true)) => Some(true),
        "any" if answers.iter().all(|answer| *answer == Some(false)) => Some(false),
        _ => None,
    }
}

/// The items of a comma list, ignoring commas in parentheses and strings.
fn split_list(list: &str) -> Vec<&str> {
    let mut items = Vec::new();
    let (mut depth, mut quoted, mut start) = (0usize, false, 0usize);
    for (at, character) in list.char_indices() {
        match character {
            '"' => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted => depth = depth.saturating_sub(1),
            ',' if !quoted && depth == 0 => {
                items.push(&list[start..at]);
                start = at + 1;
            }
            _ => {}
        }
    }
    items.push(&list[start..]);
    items.retain(|item| !item.trim().is_empty());
    items
}

#[cfg(test)]
mod tests;
