//! A change must not waive its own gaps by editing the baseline it is judged
//! against (#21193, RIPR-SPEC-0014 § Baseline Comparison).
//!
//! When the evaluated base revision is readable, a baseline identity is
//! honored only if the base revision's copy of the baseline already carries
//! it. The comparison only ever removes identities, so it cannot make a gate
//! pass more easily. When the base copy cannot be read,
//! the file is used as given and the decision says so.

use super::baseline_match::{BaselineEntry, BaselineIndex, baseline_index_from_value};
use super::input::BASELINE_IDENTITY_ARRAYS;
use super::model::*;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

const GIT_DEADLINE: Duration = Duration::from_mins(1);
const BASE_COPY_LIMIT_BYTES: usize = 64 * 1024 * 1024;
const NAMED_IN_DETAIL: usize = 5;
const MAX_LINK_HOPS: usize = 8;

/// What the consumed baseline looks like next to the base revision's copy.
#[derive(Debug, Default)]
pub(super) enum BaselineComparison {
    /// No baseline was indexed.
    #[default]
    NotIndexed,
    Compared {
        base: String,
        base_has_file: bool,
        /// Entries whose canonical gap id, or every identity, the base copies do
        /// not carry.
        not_honored: Vec<String>,
        /// Every entry that lost an identity, to mark the decisions it named.
        dropped: Vec<Dropped>,
        /// Entries honored on the merge-base copy alone: the base tip no
        /// longer carries them.
        removed_on_base: Vec<String>,
    },
    NotChecked(&'static str),
}

/// The disclosure carried by the decision report.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct BaselineChange {
    pub(super) status: &'static str,
    pub(super) base: Option<String>,
    pub(super) entries: Vec<String>,
    pub(super) removed_on_base: Vec<String>,
    pub(crate) detail: String,
}

/// The index of `baseline`, less every identity the base revision's copy does
/// not carry.
pub(super) fn honor_base_identities(
    root: &Path,
    path: &Path,
    range: Option<&GateProducerSubject>,
    baseline: &Value,
) -> (BaselineIndex, BaselineComparison) {
    let base = match base_copy(root, path, range) {
        Ok(base) => base,
        Err(why) => {
            return (
                baseline_index_from_value(baseline),
                BaselineComparison::NotChecked(why),
            );
        }
    };
    let mut entries = Vec::new();
    for field in BASELINE_IDENTITY_ARRAYS {
        let items = baseline.get(field).and_then(Value::as_array);
        for item in items.into_iter().flatten() {
            entries.extend(index_of(field, item).entries);
        }
    }
    let kept = base.carried.keep(&entries);
    let mut honored = BaselineIndex::default();
    let mut dropped = Vec::new();
    let mut not_honored = Vec::new();
    for (entry, kept) in entries.iter().zip(&kept) {
        if let Some(name) = lost_name(entry, kept) {
            add_once(&mut not_honored, name);
        }
        dropped.extend(Dropped::between(entry, kept));
        if kept.has_identity() {
            honored.entries.push(kept.clone());
        }
    }
    let mut removed_on_base = Vec::new();
    if let Some(tip) = &base.tip {
        for (kept, on_tip) in kept.iter().zip(tip.keep(&kept)) {
            if let Some(name) = lost_name(kept, &on_tip) {
                add_once(&mut removed_on_base, name);
            }
        }
    }
    let comparison = BaselineComparison::Compared {
        base: base.revision,
        base_has_file: base.has_file,
        not_honored,
        dropped,
        removed_on_base,
    };
    (honored, comparison)
}

fn add_once(names: &mut Vec<String>, name: String) {
    if !names.contains(&name) {
        names.push(name);
    }
}

/// The first few names, for a sentence.
fn name_list(names: &[String]) -> String {
    let mut listed = names
        .iter()
        .take(NAMED_IN_DETAIL)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if names.len() > NAMED_IN_DETAIL {
        listed.push_str(&format!(" and {} more", names.len() - NAMED_IN_DETAIL));
    }
    listed
}

/// Mark the decisions that a dropped identity named, and build the disclosure.
/// An unchecked baseline is disclosed only when it actually waived something.
pub(super) fn disclose(
    comparison: BaselineComparison,
    path: &str,
    acknowledgement_label: Option<&str>,
    decisions: &mut [GateDecision],
    warnings: &mut Vec<String>,
) -> Option<BaselineChange> {
    match comparison {
        BaselineComparison::NotIndexed => None,
        BaselineComparison::Compared {
            base,
            base_has_file,
            not_honored,
            dropped,
            removed_on_base,
        } => {
            let short: String = base.chars().take(12).collect();
            let mut sentences = Vec::new();
            let mut marked = false;
            for decision in decisions.iter_mut().filter(|d| d.is_baseline_new) {
                if names(&dropped, decision) {
                    marked = true;
                    decision.gate_reason.push_str(
                        "; its baseline entry is not in the base revision's copy, so it was not honored",
                    );
                }
            }
            if !not_honored.is_empty() {
                let count = not_honored.len();
                let named = name_list(&not_honored);
                let cause = if base_has_file {
                    format!(
                        "baseline {path} has {count} entry(ies) added or edited since base revision {short}"
                    )
                } else {
                    format!(
                        "base revision {short} has no baseline at {path}, so all {count} entry(ies) are new"
                    )
                };
                // Only a change with a flagged gap has something to
                // acknowledge; a baseline-only change is already the update
                // this text asks for.
                let acknowledge = acknowledgement_label
                    .filter(|_| marked)
                    .map(|label| {
                        format!(". To accept a gap flagged here, use the `{label}` label")
                    })
                    .unwrap_or_default();
                let sentence = format!(
                    "{cause}; they were not honored, so a gap they name counts as new: {named}. Entries are honored once the base revision carries them, so review and merge a baseline update on its own, before any code change that relies on it{acknowledge}"
                );
                warnings.push(sentence.clone());
                sentences.push(sentence);
            }
            // Honored as before, so no warning and no change of status.
            if !removed_on_base.is_empty() {
                sentences.push(format!(
                    "baseline {path} has {} entry(ies) that base revision {short} removed or rewrote since this change branched: {}. They were honored from the merge base; update the branch from its base to drop them",
                    removed_on_base.len(),
                    name_list(&removed_on_base)
                ));
            }
            let status = if not_honored.is_empty() {
                "entries_removed_on_base"
            } else {
                "entries_not_honored"
            };
            (!sentences.is_empty()).then(|| BaselineChange {
                status,
                base: Some(base),
                entries: not_honored,
                removed_on_base,
                detail: sentences.join(". "),
            })
        }
        BaselineComparison::NotChecked(why) => decisions
            .iter()
            .any(|decision| !decision.is_baseline_new)
            .then(|| BaselineChange {
                status: "not_checked",
                base: None,
                entries: Vec::new(),
                removed_on_base: Vec::new(),
                detail: format!(
                    "whether this change edited baseline {path} was not checked: {why}. The file was used as given; review its diff against the base branch before relying on this decision"
                ),
            }),
    }
}

struct BaseCopy {
    revision: String,
    has_file: bool,
    carried: Carried,
    /// The base tip's copy alone, empty when it has none; `None` when it could
    /// not be read.
    tip: Option<Carried>,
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
    let range = range.ok_or("the gate input records no evaluated base revision (regenerate it with `--base <revision>`)")?;
    let is_object_id = |sha: &str| sha.len() >= 7 && sha.bytes().all(|b| b.is_ascii_hexdigit());
    if !is_object_id(&range.base_sha) || !is_object_id(&range.head_sha) {
        return Err(
            "the gate input records no resolved base and head commits (regenerate it with `--base <revision>`)",
        );
    }
    let top = crate::git::run_git(root, &["rev-parse", "--show-toplevel"])
        .map(PathBuf::from)
        .map_err(
            |_error| "the gate root is not a readable Git checkout (pass a `--root` inside one)",
        )?;
    let paths = paths_in_repository(&top, root, path);
    if paths.is_empty() {
        return Err(
            "the baseline is not inside the evaluated repository (pass a `--baseline` path inside it)",
        );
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
    let mut carried = Carried::default();
    let mut has_file = false;
    let mut unreadable = None;
    let mut tip = None;
    for (position, revision) in revisions.iter().enumerate() {
        let copy = match copy_at(&top, revision, &paths) {
            Ok(copy) => copy.map(|copy| Carried::of(&copy)),
            Err(why) => {
                unreadable = unreadable.or(Some(why));
                continue;
            }
        };
        if position == 0 {
            tip = Some(copy.clone().unwrap_or_default());
        }
        if let Some(copy) = copy {
            carried.extend(copy);
            has_file = true;
        }
    }
    // One readable copy is enough to compare against.
    if !has_file {
        if let Some(why) = unreadable {
            return Err(why);
        }
        // With nothing at the base, a file the head commits, or a link or
        // submodule the change put in the way, is the change's own. A file
        // neither revision committed is not part of the change.
        let mut at_head = false;
        for relative in &paths {
            at_head |= !matches!(follow(&top, &range.head_sha, relative)?, TreePath::Absent);
        }
        if !at_head {
            return Err("the baseline is committed at neither the base nor the head revision");
        }
    }
    Ok(BaseCopy {
        revision: range.base_sha.clone(),
        has_file,
        carried,
        tip,
    })
}

/// The baseline index at `revision`, from the first of `paths` that leads
/// somewhere in its tree; `None` when none does.
fn copy_at(
    top: &Path,
    revision: &str,
    paths: &[String],
) -> Result<Option<BaselineIndex>, &'static str> {
    for relative in paths {
        let object = match follow(top, revision, relative)? {
            TreePath::Absent => continue,
            TreePath::File(object) => object,
            TreePath::Opaque => {
                return Err(
                    "the baseline path at the base revision is not a file inside the repository (a submodule, or a link that leaves it)",
                );
            }
        };
        let bytes = blob(top, &object)?;
        // Decoded like the consumed file, so an encoding the gate accepts
        // there never makes the base copy unreadable.
        let copy: Value = crate::bounded_input::decode_artifact_text(&bytes)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .ok_or(
                "the base revision's baseline is not readable JSON (fix it on the base branch)",
            )?;
        return Ok(Some(baseline_index_from_value(&copy)));
    }
    Ok(None)
}

enum TreePath {
    /// Object id of a regular file.
    File(String),
    Absent,
    /// A submodule, a link out of the repository or a link chain too long to
    /// follow: something is there, but its content is not in this tree.
    Opaque,
}

/// Where `relative` leads in the tree of `revision`, following the symlinks
/// that tree records and nothing in the worktree.
fn follow(top: &Path, revision: &str, relative: &str) -> Result<TreePath, &'static str> {
    let mut parts: Vec<String> = relative.split('/').map(str::to_string).collect();
    let mut hops = 0;
    let mut depth = 0;
    while depth < parts.len() {
        let prefix = parts[..=depth].join("/");
        let Some((mode, object)) = tree_entry(top, revision, &prefix)? else {
            return Ok(TreePath::Absent);
        };
        let leaf = depth + 1 == parts.len();
        match mode.as_str() {
            "120000" => {
                hops += 1;
                let target = String::from_utf8(blob(top, &object)?).ok();
                let target = target
                    .filter(|_| hops <= MAX_LINK_HOPS)
                    .and_then(|target| link_target(top, &parts[..depth], &target));
                let Some(mut target) = target else {
                    return Ok(TreePath::Opaque);
                };
                target.extend(parts.drain(depth + 1..));
                parts = target;
                depth = 0;
            }
            "160000" => return Ok(TreePath::Opaque),
            "040000" if !leaf => depth += 1,
            _ if leaf && mode.starts_with("100") => return Ok(TreePath::File(object)),
            _ => return Ok(TreePath::Absent),
        }
    }
    Ok(TreePath::Absent)
}

/// The repository path a link in `directory` points at; `None` when it leaves
/// the repository.
fn link_target(top: &Path, directory: &[String], target: &str) -> Option<Vec<String>> {
    let target = Path::new(target);
    let (mut parts, target) = if target.is_absolute() {
        (Vec::new(), target.strip_prefix(top).ok()?)
    } else {
        (directory.to_vec(), target)
    };
    for component in target.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop()?;
            }
            Component::Normal(name) => parts.push(name.to_str()?.to_string()),
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(parts)
}

fn blob(top: &Path, object: &str) -> Result<Vec<u8>, &'static str> {
    crate::git::run_git_output_with_deadline_and_limit(
        top,
        &["cat-file", "blob", object],
        GIT_DEADLINE,
        BASE_COPY_LIMIT_BYTES,
    )
    .ok()
    .filter(|output| output.status.success())
    .map(|output| output.stdout)
    .ok_or("the base revision's baseline could not be read (fetch that revision in full)")
}

/// The names the baseline can have in the repository, in Git's spelling and
/// in lookup order. First the path as configured, which the evaluated change
/// cannot redirect by turning a directory into a symlink; then the path with
/// its directory resolved in the worktree, for a link that no tree records.
/// The file name is never resolved.
fn paths_in_repository(top: &Path, root: &Path, path: &Path) -> Vec<String> {
    let Ok(top) = top.canonicalize() else {
        return Vec::new();
    };
    let configured = configured_name(&top, root, path);
    let resolved = std::path::absolute(super::resolve_root_path(root, path))
        .ok()
        .and_then(|absolute| {
            let directory = absolute.parent()?.canonicalize().ok()?;
            let inside = directory.join(absolute.file_name()?);
            git_spelling(inside.strip_prefix(&top).ok()?)
        });
    let mut paths: Vec<String> = configured.into_iter().collect();
    if let Some(resolved) = resolved
        && !paths.contains(&resolved)
    {
        paths.push(resolved);
    }
    paths
}

/// The configured path relative to `top` (canonical), without following
/// anything below it: a relative path joins the canonical root, and an
/// absolute one is cut at its first ancestor that is the repository.
fn configured_name(top: &Path, root: &Path, path: &Path) -> Option<String> {
    if path.is_relative() {
        let joined = lexical(&root.canonicalize().ok()?.join(path));
        return git_spelling(joined.strip_prefix(top).ok()?);
    }
    let absolute = lexical(path);
    let ancestors: Vec<&Path> = absolute.ancestors().collect();
    let repository = ancestors
        .into_iter()
        .rev()
        .find(|ancestor| ancestor.canonicalize().is_ok_and(|real| real == top))?;
    git_spelling(absolute.strip_prefix(repository).ok()?)
}

fn lexical(path: &Path) -> PathBuf {
    let mut clean = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                clean.pop();
            }
            other => clean.push(other),
        }
    }
    clean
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
    .map_err(|_error| "a revision of the evaluated range could not be listed (fetch it in full)")?;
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

/// What a copy of the baseline lets the gate join, looked up per identity.
#[derive(Clone, Debug, Default)]
struct Carried {
    /// How many entries carry each canonical gap id: one entry covers one gap.
    gaps: BTreeMap<String, usize>,
    /// The entries that carry each position selector.
    positions: BTreeMap<String, Holders>,
}

/// The entries behind one position selector. An entry without a canonical gap
/// id joins whatever stands at its position; one with an id joins there only a
/// gap that has none.
#[derive(Clone, Debug, Default)]
struct Holders {
    unnamed: bool,
    gaps: BTreeSet<String>,
}

impl Carried {
    fn of(index: &BaselineIndex) -> Self {
        let mut carried = Self::default();
        for entry in &index.entries {
            if let Some(gap) = &entry.canonical_gap_id {
                *carried.gaps.entry(gap.clone()).or_default() += 1;
            }
            for position in entry.selectors.iter().chain(&entry.fallback) {
                let holders = carried.positions.entry(position.clone()).or_default();
                match &entry.canonical_gap_id {
                    Some(gap) => {
                        holders.gaps.insert(gap.clone());
                    }
                    None => holders.unnamed = true,
                }
            }
        }
        carried
    }

    /// Add what another copy carries. A gap in both copies is one gap.
    fn extend(&mut self, other: Self) {
        for (gap, count) in other.gaps {
            let held = self.gaps.entry(gap).or_default();
            *held = count.max(*held);
        }
        for (position, holders) in other.positions {
            let held = self.positions.entry(position).or_default();
            held.unnamed |= holders.unnamed;
            held.gaps.extend(holders.gaps);
        }
    }

    /// For each entry, the part that joins nothing this copy does not join.
    fn keep(&self, entries: &[BaselineEntry]) -> Vec<BaselineEntry> {
        // Where a gap has more entries than this copy, the ones that stand
        // where this copy has them are the reviewed ones.
        let mut order: Vec<usize> = (0..entries.len()).collect();
        order.sort_by_key(|&at| !self.has_in_place(&entries[at]));
        let mut left = self.gaps.clone();
        let mut kept = vec![BaselineEntry::default(); entries.len()];
        for at in order {
            let entry = &entries[at];
            let gap = entry.canonical_gap_id.clone().filter(|gap| {
                left.get_mut(gap).is_some_and(|count| {
                    let free = *count > 0;
                    *count = count.saturating_sub(1);
                    free
                })
            });
            // Without its gap id an entry would join any gap at its position,
            // so what is left of it has to be as open in this copy.
            let joins = |position: &&String| {
                self.positions.get(*position).is_some_and(|holders| {
                    holders.unnamed || gap.as_ref().is_some_and(|gap| holders.gaps.contains(gap))
                })
            };
            kept[at] = BaselineEntry {
                selectors: entry.selectors.iter().filter(joins).cloned().collect(),
                fallback: entry.fallback.as_ref().filter(joins).cloned(),
                canonical_gap_id: gap,
            };
        }
        kept
    }

    fn has_in_place(&self, entry: &BaselineEntry) -> bool {
        entry.canonical_gap_id.as_ref().is_some_and(|gap| {
            entry.selectors.iter().any(|position| {
                self.positions
                    .get(position)
                    .is_some_and(|holders| holders.gaps.contains(gap))
            })
        })
    }
}

/// How to name what an entry lost when it was cut down to `kept`: its
/// canonical gap id, or the entry when nothing is left. A lost line, seam or
/// source id alone is not named, because a recreated baseline changes those
/// whenever a line moves.
fn lost_name(entry: &BaselineEntry, kept: &BaselineEntry) -> Option<String> {
    let lost = entry
        .canonical_gap_id
        .as_ref()
        .filter(|_| kept.canonical_gap_id.is_none());
    let whole = || {
        let first = entry.selectors.first().or(entry.fallback.as_ref());
        first.filter(|_| !kept.has_identity())
    };
    lost.or_else(whole)
        .map(|name| name.chars().filter(|c| !c.is_control()).collect())
}

/// The identities one entry lost.
#[derive(Debug)]
pub(super) struct Dropped {
    lost: BaselineEntry,
    /// The canonical gap id the entry carried, kept or not.
    gap: Option<String>,
}

impl Dropped {
    fn between(entry: &BaselineEntry, kept: &BaselineEntry) -> Option<Self> {
        let lost = BaselineEntry {
            canonical_gap_id: entry
                .canonical_gap_id
                .clone()
                .filter(|_| kept.canonical_gap_id.is_none()),
            selectors: entry
                .selectors
                .iter()
                .filter(|selector| !kept.selectors.contains(selector))
                .cloned()
                .collect(),
            fallback: entry.fallback.clone().filter(|_| kept.fallback.is_none()),
        };
        lost.has_identity().then(|| Self {
            lost,
            gap: entry.canonical_gap_id.clone(),
        })
    }
}

/// Whether a dropped identity named this decision's gap. It only picks which
/// reasons to annotate and whether to offer the acknowledgement label; it
/// never changes a verdict. The filter runs before candidates are matched, so
/// it knows what was dropped but not which candidates that would have joined.
fn names(dropped: &[Dropped], decision: &GateDecision) -> bool {
    let fallback = super::fallback_identity_for(
        decision.placement.path.as_deref(),
        decision.placement.line,
        decision.static_class.as_deref(),
    );
    let ids: Vec<&String> = [
        decision.canonical_gap_id.as_ref(),
        decision.gap_id.as_ref(),
        decision.seam_id.as_ref(),
        Some(&decision.source_id),
    ]
    .into_iter()
    .flatten()
    .collect();
    dropped.iter().any(|Dropped { lost, gap }| {
        if lost
            .canonical_gap_id
            .as_ref()
            .is_some_and(|gap| ids.contains(&gap))
        {
            return true;
        }
        let at_position = lost.selectors.iter().any(|id| ids.contains(&id))
            || lost.fallback.is_some() && lost.fallback == fallback;
        at_position && (gap.is_none() || decision.canonical_gap_id.is_none())
    })
}

#[cfg(test)]
mod tests;
