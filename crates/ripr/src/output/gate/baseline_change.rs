//! A change must not waive its own gaps by editing the baseline it is judged
//! against (#21193, RIPR-SPEC-0014 § Baseline Comparison).
//!
//! When the evaluated base revision is readable, a baseline entry is honored
//! only if the base revision's copy of the baseline already carries every
//! identity it joins on. The comparison only ever removes entries, so it
//! cannot make a gate pass more easily. When the base copy cannot be read,
//! the file is used as given and the decision says so.

use super::input::{BASELINE_IDENTITY_ARRAYS, baseline_index_from_value};
use super::model::*;
use serde_json::{Map, Value};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

const GIT_DEADLINE: Duration = Duration::from_mins(1);
const BASE_COPY_LIMIT_BYTES: usize = 64 * 1024 * 1024;
const NAMED_IN_DETAIL: usize = 5;

/// What the consumed baseline looks like next to the base revision's copy.
#[derive(Debug, Default)]
pub(super) enum BaselineComparison {
    /// No baseline was indexed, or the base copy carries every entry.
    #[default]
    NothingAdded,
    NotHonored {
        base: String,
        base_has_file: bool,
        entries: Vec<String>,
        /// Index of the entries left out, to mark the decisions they named.
        dropped: BaselineIndex,
    },
    NotChecked(&'static str),
}

/// The disclosure carried by the decision report.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct BaselineChange {
    pub(super) status: &'static str,
    pub(super) base: Option<String>,
    pub(super) entries: Vec<String>,
    pub(crate) detail: String,
}

/// Drop from `baseline` every entry the base revision's copy does not carry.
pub(super) fn honor_base_entries(
    root: &Path,
    path: &Path,
    range: Option<&GateProducerSubject>,
    baseline: Value,
) -> (Value, BaselineComparison) {
    let base = match base_copy(root, path, range) {
        Ok(base) => base,
        Err(why) => return (baseline, BaselineComparison::NotChecked(why)),
    };
    let mut honored = baseline;
    let mut dropped_items = Map::new();
    let mut entries: Vec<String> = Vec::new();
    if let Some(object) = honored.as_object_mut() {
        for field in BASELINE_IDENTITY_ARRAYS {
            let Some(items) = object.get_mut(field).and_then(Value::as_array_mut) else {
                continue;
            };
            let mut dropped = Vec::new();
            items.retain(|item| {
                let index = index_of(field, item);
                let known = carries(&base.index, &index);
                if !known {
                    let name = entry_name(item, &index);
                    if !entries.contains(&name) {
                        entries.push(name);
                    }
                    dropped.push(item.clone());
                }
                known
            });
            if !dropped.is_empty() {
                dropped_items.insert(field.to_string(), Value::Array(dropped));
            }
        }
    }
    let comparison = if entries.is_empty() {
        BaselineComparison::NothingAdded
    } else {
        BaselineComparison::NotHonored {
            base: base.revision,
            base_has_file: base.has_file,
            entries,
            dropped: baseline_index_from_value(&Value::Object(dropped_items)),
        }
    };
    (honored, comparison)
}

/// Mark the decisions that a dropped entry named, and build the disclosure.
/// An unchecked baseline is disclosed only when it actually waived something.
pub(super) fn disclose(
    comparison: BaselineComparison,
    path: &str,
    acknowledgement_label: Option<&str>,
    decisions: &mut [GateDecision],
    warnings: &mut Vec<String>,
) -> Option<BaselineChange> {
    match comparison {
        BaselineComparison::NothingAdded => None,
        BaselineComparison::NotHonored {
            base,
            base_has_file,
            entries,
            dropped,
        } => {
            let mut marked = false;
            for decision in decisions.iter_mut().filter(|d| d.is_baseline_new) {
                if names(&dropped, decision) {
                    marked = true;
                    decision.gate_reason.push_str(
                        "; its baseline entry is not in the base revision's copy, so it was not honored",
                    );
                }
            }
            let short: String = base.chars().take(12).collect();
            let count = entries.len();
            let mut named = entries
                .iter()
                .take(NAMED_IN_DETAIL)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            if count > NAMED_IN_DETAIL {
                named.push_str(&format!(" and {} more", count - NAMED_IN_DETAIL));
            }
            let cause = if base_has_file {
                format!(
                    "baseline {path} has {count} entry(ies) added or edited since base revision {short}"
                )
            } else {
                format!(
                    "base revision {short} has no baseline at {path}, so all {count} entry(ies) are new"
                )
            };
            // Only a change with a flagged gap has something to acknowledge;
            // a baseline-only change is already the update this text asks for.
            let acknowledge = acknowledgement_label
                .filter(|_| marked)
                .map(|label| format!(". To accept a gap flagged here, use the `{label}` label"))
                .unwrap_or_default();
            let detail = format!(
                "{cause}; they were not honored, so a gap they name counts as new: {named}. Entries are honored once the base revision carries them, so review and merge a baseline update on its own, before any code change that relies on it{acknowledge}"
            );
            warnings.push(detail.clone());
            Some(BaselineChange {
                status: "entries_not_honored",
                base: Some(base),
                entries,
                detail,
            })
        }
        BaselineComparison::NotChecked(why) => decisions
            .iter()
            .any(|decision| !decision.is_baseline_new)
            .then(|| BaselineChange {
                status: "not_checked",
                base: None,
                entries: Vec::new(),
                detail: format!(
                    "whether this change edited baseline {path} was not checked: {why}. The file was used as given; review its diff against the base branch before relying on this decision"
                ),
            }),
    }
}

struct BaseCopy {
    revision: String,
    has_file: bool,
    index: BaselineIndex,
}

/// The identities the baseline carried before the evaluated change: the copy
/// at the base revision, plus the one at its merge base with the head (the
/// start of the evaluated diff when the base branch has moved). `Err` says why
/// no comparison was possible.
fn base_copy(
    root: &Path,
    path: &Path,
    range: Option<&GateProducerSubject>,
) -> Result<BaseCopy, &'static str> {
    let range = range.ok_or("the gate input records no evaluated base revision")?;
    let is_object_id = |sha: &str| sha.len() >= 7 && sha.bytes().all(|b| b.is_ascii_hexdigit());
    if !is_object_id(&range.base_sha) || !is_object_id(&range.head_sha) {
        return Err("the gate input records no resolved base and head commits");
    }
    let top = crate::git::run_git(root, &["rev-parse", "--show-toplevel"])
        .map(PathBuf::from)
        .map_err(|_error| "the gate root is not a readable Git checkout")?;
    let paths = paths_in_repository(&top, root, path);
    if paths.is_empty() {
        return Err("the baseline is not inside the evaluated repository");
    }
    let commit = format!("{}^{{commit}}", range.base_sha);
    crate::git::run_git(&top, &["rev-parse", "--verify", "--quiet", &commit]).map_err(|_error| {
        "the base commit is not in this checkout (fetch it, for example with `fetch-depth: 0`)"
    })?;
    let mut revisions = vec![range.base_sha.clone()];
    if let Ok(merge_base) =
        crate::git::run_git(&top, &["merge-base", &range.base_sha, &range.head_sha])
        && !revisions.contains(&merge_base)
    {
        revisions.push(merge_base);
    }
    let mut index = BaselineIndex::default();
    let mut has_file = false;
    let mut unreadable = None;
    for revision in &revisions {
        match copy_at(&top, revision, &paths) {
            Ok(None) => {}
            Ok(Some(copy)) => {
                index.identities.extend(copy.identities);
                for (fallback, ids) in copy.fallback_canonical {
                    index
                        .fallback_canonical
                        .entry(fallback)
                        .or_default()
                        .extend(ids);
                }
                has_file = true;
            }
            Err(why) => unreadable = unreadable.or(Some(why)),
        }
    }
    // One readable copy is enough to compare against.
    if !has_file {
        if let Some(why) = unreadable {
            return Err(why);
        }
        // A file neither revision committed is not part of the change.
        let mut at_head = false;
        for relative in &paths {
            at_head |= tree_entry(&top, &range.head_sha, relative)?.is_some();
        }
        if !at_head {
            return Err("the baseline is committed at neither the base nor the head revision");
        }
    }
    Ok(BaseCopy {
        revision: range.base_sha.clone(),
        has_file,
        index,
    })
}

/// The baseline index at `revision`, from the first of `paths` that exists
/// there; `None` when none does.
fn copy_at(
    top: &Path,
    revision: &str,
    paths: &[String],
) -> Result<Option<BaselineIndex>, &'static str> {
    for relative in paths {
        let Some((mode, object)) = tree_entry(top, revision, relative)? else {
            continue;
        };
        if !mode.starts_with("100") {
            return Err("the baseline path is not a regular file at the base revision");
        }
        let output = crate::git::run_git_output_with_deadline_and_limit(
            top,
            &["cat-file", "blob", &object],
            GIT_DEADLINE,
            BASE_COPY_LIMIT_BYTES,
        )
        .ok()
        .filter(|output| output.status.success())
        .ok_or("the base revision's baseline could not be read")?;
        // Decoded like the consumed file, so an encoding the gate accepts
        // there never makes the base copy unreadable.
        let copy: Value = crate::bounded_input::decode_artifact_text(&output.stdout)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .ok_or("the base revision's baseline is not readable JSON")?;
        return Ok(Some(baseline_index_from_value(&copy)));
    }
    Ok(None)
}

/// The names the baseline can have in the repository, in Git's spelling and
/// in lookup order. First the path as configured, which the evaluated change
/// cannot redirect by turning a directory into a symlink; then the path with
/// its directory resolved, for a layout that already used a symlink at the
/// base. The file name is never resolved.
fn paths_in_repository(top: &Path, root: &Path, path: &Path) -> Vec<String> {
    let Ok(absolute) = std::path::absolute(super::resolve_root_path(root, path)) else {
        return Vec::new();
    };
    let mut literal = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                literal.pop();
            }
            other => literal.push(other),
        }
    }
    let resolved = absolute
        .parent()
        .and_then(|directory| directory.canonicalize().ok())
        .zip(absolute.file_name())
        .zip(top.canonicalize().ok())
        .and_then(|((directory, name), top)| {
            git_spelling(directory.join(name).strip_prefix(&top).ok()?)
        });
    let mut paths: Vec<String> = literal
        .strip_prefix(top)
        .ok()
        .and_then(git_spelling)
        .into_iter()
        .collect();
    if let Some(resolved) = resolved
        && !paths.contains(&resolved)
    {
        paths.push(resolved);
    }
    paths
}

fn git_spelling(relative: &Path) -> Option<String> {
    let parts = relative
        .components()
        .map(|part| part.as_os_str().to_str())
        .collect::<Option<Vec<_>>>()?;
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// Mode and object id of `relative` at `revision`; `None` when absent.
fn tree_entry(
    top: &Path,
    revision: &str,
    relative: &str,
) -> Result<Option<(String, String)>, &'static str> {
    let listing = crate::git::run_git(
        top,
        &[
            "--literal-pathspecs",
            "ls-tree",
            "--full-tree",
            revision,
            "--",
            relative,
        ],
    )
    .map_err(|_error| "a revision of the evaluated range could not be listed")?;
    let mut fields = listing.split_whitespace();
    Ok(match (fields.next(), fields.next(), fields.next()) {
        (Some(mode), Some(_kind), Some(object)) => Some((mode.to_string(), object.to_string())),
        _ => None,
    })
}

fn index_of(field: &str, item: &Value) -> BaselineIndex {
    let mut document = Map::new();
    document.insert(field.to_string(), Value::Array(vec![item.clone()]));
    baseline_index_from_value(&Value::Object(document))
}

/// Whether `base` already joins everything `entry` would join.
fn carries(base: &BaselineIndex, entry: &BaselineIndex) -> bool {
    entry.identities.is_subset(&base.identities)
        && entry.fallback_canonical.iter().all(|(fallback, ids)| {
            base.identities.contains(fallback)
                || base
                    .fallback_canonical
                    .get(fallback)
                    .is_some_and(|known| ids.is_subset(known))
        })
}

fn entry_name(item: &Value, index: &BaselineIndex) -> String {
    let name = crate::output::baseline_delta::canonical_gap_id_from_value(item)
        .or_else(|| index.identities.iter().next().cloned())
        .or_else(|| index.fallback_canonical.keys().next().cloned())
        .unwrap_or_default();
    name.chars().filter(|c| !c.is_control()).collect()
}

/// Whether a dropped entry named this decision's gap. It only picks which
/// reasons to annotate and whether to offer the acknowledgement label; it
/// never changes a verdict. The filter runs before candidates are matched, so
/// it knows what was dropped but not which candidates that would have joined.
fn names(dropped: &BaselineIndex, decision: &GateDecision) -> bool {
    let fallback = super::fallback_identity_for(
        decision.placement.path.as_deref(),
        decision.placement.line,
        decision.static_class.as_deref(),
    );
    let by_id = [
        decision.canonical_gap_id.as_ref(),
        decision.gap_id.as_ref(),
        decision.seam_id.as_ref(),
        Some(&decision.source_id),
        fallback.as_ref(),
    ]
    .into_iter()
    .flatten()
    .any(|id| dropped.identities.contains(id));
    by_id
        || fallback.is_some_and(|fallback| {
            dropped
                .fallback_canonical
                .get(&fallback)
                .is_some_and(|ids| {
                    ids.iter().any(|id| {
                        crate::output::baseline_delta::canonical_identity_divergence(
                            Some(id),
                            decision.canonical_gap_id.as_deref(),
                        )
                        .is_none()
                    })
                })
        })
}
