//! Read-only mechanical-copy comparison for the #16601 resolution manifest.

use super::{git, git_output, validate_sha};
use crate::command::PLANNED_SPEC_COMPARISON;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub(super) type Family = BTreeMap<String, Vec<toml::Value>>;
const FIRST: usize = 391;
const LAST: usize = 406;

pub(super) fn compare(args: &[String]) -> Result<(), String> {
    let [phase, swarm_repo, swarm_sha, source_repo, source_sha] = args else {
        return Err(PLANNED_SPEC_COMPARISON.into());
    };
    if !matches!(phase.as_str(), "inventory" | "integrated") {
        return Err(PLANNED_SPEC_COMPARISON.into());
    }
    let swarm = inventory(Path::new(swarm_repo), swarm_sha)?;
    let source = inventory(Path::new(source_repo), source_sha)?;
    let empty = Family::new();
    let mut needs_review = false;
    for (id, expected) in &swarm {
        let actual = source.get(id).unwrap_or(&empty);
        let (line, review) = family_status(id, expected, actual, phase == "inventory");
        println!("{line}");
        needs_review |= review;
    }
    if needs_review {
        Err("review the named families in the resolution manifest".into())
    } else {
        Ok(())
    }
}

/// Renders one family's comparison line and whether it needs controller review.
pub(super) fn family_status(
    id: &str,
    expected: &Family,
    actual: &Family,
    inventory: bool,
) -> (String, bool) {
    let docs = expected
        .keys()
        .filter(|p| p.starts_with("docs/specs/"))
        .count();
    let primary_count = |kind: &str| {
        expected
            .get(kind)
            .into_iter()
            .flatten()
            .filter(|r| r.get("id").and_then(toml::Value::as_str) == Some(id))
            .count()
    };
    if docs != 1
        || primary_count("behavior") != 1
        || primary_count("artifact") != 1
        || !expected.contains_key(&format!("docs/spec-index.d/{id}.md"))
        || !expected.contains_key(&format!("policy/doc-artifacts.d/{id}.toml"))
    {
        (
            format!("{id}: incomplete or duplicate swarm registration"),
            true,
        )
    } else if actual.is_empty() && inventory {
        (format!("{id}: swarm only"), false)
    } else if expected == actual {
        (format!("{id}: matching copy"), false)
    } else {
        let differences: BTreeSet<_> = expected
            .keys()
            .chain(actual.keys())
            .filter(|key| expected.get(*key) != actual.get(*key))
            .map(String::as_str)
            .collect();
        let named = differences.into_iter().collect::<Vec<_>>().join(", ");
        (format!("{id}: review required: {named}"), true)
    }
}

pub(super) fn inventory(repo: &Path, sha: &str) -> Result<BTreeMap<String, Family>, String> {
    validate_sha("comparison input", "commit", sha)?;
    if !git(repo, &["rev-parse", "--show-prefix"])?
        .trim()
        .is_empty()
    {
        return Err(format!("pass the repository root for {}", repo.display()));
    }
    if git(repo, &["--no-replace-objects", "cat-file", "-t", sha])?.trim() != "commit" {
        return Err(format!("{sha} must name a commit in {}", repo.display()));
    }
    let mut families: BTreeMap<_, _> = (FIRST..=LAST)
        .map(|n| (format!("RIPR-SPEC-{n:04}"), Family::new()))
        .collect();
    let tree = git(
        repo,
        &[
            "--no-replace-objects",
            "ls-tree",
            "-rz",
            sha,
            "--",
            "docs/specs",
            "docs/spec-index.d",
            "policy/doc-artifacts.d",
            "fixtures",
        ],
    )?;
    for entry in tree.split_terminator('\0') {
        let (metadata, path) = entry.split_once('\t').ok_or("invalid ls-tree entry")?;
        let Some((parent, name)) = path.rsplit_once('/') else {
            continue;
        };
        let id = if path.starts_with("fixtures/dotnet-evidence-contract-corpus/") {
            "RIPR-SPEC-0393"
        } else if matches!(
            parent,
            "docs/specs" | "docs/spec-index.d" | "policy/doc-artifacts.d"
        ) || parent.ends_with("/spec-scopes")
        {
            let Some((id, suffix)) = name.split_at_checked("RIPR-SPEC-0000".len()) else {
                continue;
            };
            if !suffix.starts_with(['.', '-']) {
                continue;
            }
            id
        } else {
            continue;
        };
        if let Some(family) = families.get_mut(id) {
            family.insert(path.into(), vec![toml::Value::String(metadata.into())]);
        }
    }

    // Locate matching registrations by content. The shared ledger and fragments
    // have the same row vocabulary, and unrelated rows can change independently.
    let hits = git_output(
        repo,
        &[
            "--no-replace-objects",
            "grep",
            "-lz",
            "-E",
            "RIPR-SPEC-0(39[1-9]|40[0-6])",
            sha,
            "--",
            ".ripr/traceability.toml",
            ".ripr/traceability.d/*.toml",
            "docs/specs/README.md",
            "policy/doc-artifacts.toml",
            "policy/doc-artifacts.d/*.toml",
        ],
    )?;
    if hits.status.code() == Some(1) {
        return Ok(families);
    }
    if !hits.status.success() {
        return Err(format!(
            "cannot inventory registrations at {sha}: {}",
            String::from_utf8_lossy(&hits.stderr)
        ));
    }
    let paths = std::str::from_utf8(&hits.stdout).map_err(|e| e.to_string())?;
    for object in paths.split_terminator('\0') {
        let blob = git_output(repo, &["--no-replace-objects", "show", object])?;
        if !blob.status.success() {
            return Err(format!(
                "cannot read {object}: {}",
                String::from_utf8_lossy(&blob.stderr)
            ));
        }
        let content = std::str::from_utf8(&blob.stdout).map_err(|e| format!("{object}: {e}"))?;
        if object.ends_with(":docs/specs/README.md") {
            for line in content.lines() {
                let Some((label, _)) = line
                    .trim_start_matches([' ', '|'])
                    .strip_prefix('[')
                    .and_then(|s| s.split_once(']'))
                else {
                    continue;
                };
                if let Some(family) = families.get_mut(label) {
                    family
                        .entry("shared index row".into())
                        .or_default()
                        .push(line.into());
                }
            }
            continue;
        }
        let table: toml::Table = toml::from_str(content).map_err(|e| format!("{object}: {e}"))?;
        for kind in ["behavior", "extend", "artifact"] {
            let Some(rows) = table.get(kind) else {
                continue;
            };
            for row in rows
                .as_array()
                .ok_or_else(|| format!("{object}: expected {kind} rows"))?
            {
                let id = row
                    .get("id")
                    .and_then(toml::Value::as_str)
                    .ok_or_else(|| format!("{object}: missing {kind} ID"))?;
                // A second behavior can keep the same spec path under another ID,
                // and a shared artifact row names its spec through `path`.
                let spec_id = row
                    .get("spec")
                    .or_else(|| row.get("path"))
                    .and_then(toml::Value::as_str)
                    .and_then(|p| p.rsplit('/').next())
                    .and_then(|name| name.split_at_checked("RIPR-SPEC-0000".len()))
                    .and_then(|(prefix, rest)| rest.starts_with('-').then_some(prefix));
                if let Some(other) = spec_id.filter(|other| *other != id)
                    && let Some(family) = families.get_mut(other)
                {
                    family.entry(kind.into()).or_default().push(row.clone());
                }
                if let Some(family) = families.get_mut(id) {
                    family.entry(kind.into()).or_default().push(row.clone());
                }
            }
        }
    }
    Ok(families)
}

#[cfg(test)]
mod tests {
    use super::{Family, family_status};

    const ID: &str = "RIPR-SPEC-0391";

    fn row(id: &str) -> toml::Value {
        let mut table = toml::Table::new();
        table.insert("id".into(), toml::Value::String(id.into()));
        toml::Value::Table(table)
    }

    fn complete_family(spec_blob: &str) -> Family {
        let blob = |s: &str| vec![toml::Value::String(s.into())];
        let mut family = Family::new();
        family.insert(format!("docs/specs/{ID}-ruby.md"), blob(spec_blob));
        family.insert(format!("docs/spec-index.d/{ID}.md"), blob("index"));
        family.insert(
            format!("policy/doc-artifacts.d/{ID}.toml"),
            blob("artifact"),
        );
        family.insert("behavior".into(), vec![row(ID)]);
        family.insert("artifact".into(), vec![row(ID)]);
        family
    }

    #[test]
    fn inventory_phase_accepts_an_absent_public_family() {
        let swarm = complete_family("a");
        let status = family_status(ID, &swarm, &Family::new(), true);
        assert_eq!(status, (format!("{ID}: swarm only"), false));
    }

    #[test]
    fn integrated_phase_requires_review_for_an_absent_family() {
        let swarm = complete_family("a");
        let (line, review) = family_status(ID, &swarm, &Family::new(), false);
        assert!(review, "{line}");
        assert!(
            line.starts_with(&format!("{ID}: review required: ")),
            "{line}"
        );
    }

    #[test]
    fn matching_copy_passes_in_both_phases() {
        let swarm = complete_family("a");
        for inventory in [true, false] {
            let status = family_status(ID, &swarm, &swarm.clone(), inventory);
            assert_eq!(status, (format!("{ID}: matching copy"), false));
        }
    }

    #[test]
    fn differing_copy_names_only_the_changed_artifact() {
        let swarm = complete_family("a");
        let source = complete_family("b");
        let status = family_status(ID, &swarm, &source, true);
        assert_eq!(
            status,
            (
                format!("{ID}: review required: docs/specs/{ID}-ruby.md"),
                true
            )
        );
    }

    #[test]
    fn duplicate_swarm_behavior_is_refused_before_comparison() {
        let mut swarm = complete_family("a");
        swarm.insert("behavior".into(), vec![row(ID), row(ID)]);
        let status = family_status(ID, &swarm, &swarm.clone(), true);
        assert_eq!(
            status,
            (
                format!("{ID}: incomplete or duplicate swarm registration"),
                true
            )
        );
    }

    #[test]
    fn missing_swarm_index_fragment_is_refused() {
        let mut swarm = complete_family("a");
        swarm.remove(&format!("docs/spec-index.d/{ID}.md"));
        let (line, review) = family_status(ID, &swarm, &Family::new(), true);
        assert!(review, "{line}");
        assert!(
            line.ends_with("incomplete or duplicate swarm registration"),
            "{line}"
        );
    }
}
