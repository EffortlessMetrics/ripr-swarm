//! Owner opt-outs read from the changed owner's attributes and the scopes
//! that enclose it (#13819, #13910).
//!
//! A cargo-mutants codebase marks code it deliberately does not
//! mutation-test with `#[mutants::skip]` (or
//! `#[cfg_attr(<predicate>, mutants::skip)]`). cargo-mutants honors the
//! attribute on the function itself, on an enclosing `impl` or `trait` block,
//! on an enclosing inline module and as an inner `#![mutants::skip]` at the
//! top of the file, and mutates nothing inside a skipped scope. The facts
//! normalizer owns the attribute recognition
//! ([`attributes_define_mutants_skip`]) and the parser owns the ancestry
//! ([`enclosing_scopes`]); this module only pairs each Rust finding with its
//! probe owner and reports which findings that owner, or a scope enclosing
//! it, opted out of.
//!
//! The fact is static and conservative. It changes no class, adds no credit
//! and makes no runtime claim: the app layer withholds the named findings
//! from actionable output and discloses the count, scope and reason.
//!
//! Only parser-backed attributes count. The lexical fallback leaves a
//! function's `attrs` empty and a file that does not parse cleanly yields no
//! enclosing scopes, so an owner read that way is never opted out and its
//! findings keep reporting (the safe direction for a disclosure). A
//! `#[mutants::skip] mod name;` declaration is not followed into the module's
//! own file (a documented bound; the miss keeps findings reporting).

use crate::analysis::facts::{FunctionFact, RustIndex, attributes_define_mutants_skip};
use crate::analysis::syntax::{EnclosingScopeKind, enclosing_scopes};
use crate::domain::Finding;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

/// Why an owner's findings are withheld.
///
/// Serialized (as the same stable token [`Self::as_str`] returns) because a
/// repo seam carries its owner's opt-out through the classified seam caches
/// (#14139).
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub(crate) enum OwnerOptOutReason {
    /// The owner, or a scope enclosing it, carries `#[mutants::skip]`,
    /// directly or through `cfg_attr`.
    #[serde(rename = "owner_mutants_skip")]
    MutantsSkip,
}

impl OwnerOptOutReason {
    /// Stable machine token, shared by human and JSON output.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::MutantsSkip => "owner_mutants_skip",
        }
    }
}

/// Which scope carried the opt-out attribute (#13910).
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub(crate) enum OwnerOptOutScope {
    /// The owner function itself, or a function whose body declares it.
    Fn,
    /// An enclosing `impl` block.
    Impl,
    /// An enclosing `trait` block.
    Trait,
    /// An enclosing inline module.
    Module,
    /// The owner's file, through an inner `#![mutants::skip]`.
    File,
}

impl OwnerOptOutScope {
    /// Stable machine token, shared by human, explain and JSON output.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Fn => "fn",
            Self::Impl => "impl",
            Self::Trait => "trait",
            Self::Module => "module",
            Self::File => "file",
        }
    }

    fn from_enclosing(kind: EnclosingScopeKind) -> Self {
        match kind {
            EnclosingScopeKind::Fn => Self::Fn,
            EnclosingScopeKind::Impl => Self::Impl,
            EnclosingScopeKind::Trait => Self::Trait,
            EnclosingScopeKind::Module => Self::Module,
            EnclosingScopeKind::File => Self::File,
        }
    }
}

/// One finding withheld because its owner opted out.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OwnerOptOut {
    /// The withheld finding's id.
    pub(crate) finding_id: String,
    /// The owner function's name as written.
    pub(crate) owner: String,
    pub(crate) reason: OwnerOptOutReason,
    /// The scope that carried the attribute.
    pub(crate) scope: OwnerOptOutScope,
    /// That scope's name as written: an enclosing function's, trait's or
    /// module's name, the impl's `Type` or `Trait for Type`; empty for the
    /// owner function itself and for the file.
    pub(crate) scope_label: String,
}

/// The opt-out decided for one owner function: its scope and that scope's
/// label, or `None` when nothing opts it out.
type Decision = Option<(OwnerOptOutScope, String)>;

/// Owner opt-outs for `findings`, in `findings` order. A finding with no
/// probe owner, or whose owner is not a parser-indexed function, is never
/// opted out. When several indexed functions share the owner's id, every one
/// of them must be opted out (fail closed on an ambiguous owner).
pub(crate) fn rust_owner_opt_outs(index: &RustIndex, findings: &[Finding]) -> Vec<OwnerOptOut> {
    let owner_ids: BTreeSet<&str> = findings
        .iter()
        .filter_map(|finding| finding.probe.owner.as_ref())
        .map(|owner| owner.0.as_str())
        .collect();
    if owner_ids.is_empty() {
        return Vec::new();
    }
    let owners: Vec<&FunctionFact> = index
        .functions()
        .iter()
        .filter(|function| owner_ids.contains(function.id.0.as_str()))
        .collect();
    let decisions = decide(index, &owners);
    let mut by_id: BTreeMap<&str, Option<(&str, &Decision)>> = BTreeMap::new();
    for (function, decision) in owners.iter().zip(&decisions) {
        let entry = by_id
            .entry(function.id.0.as_str())
            .or_insert(Some((function.name.as_str(), decision)));
        if decision.is_none() {
            *entry = None;
        }
    }
    findings
        .iter()
        .filter_map(|finding| {
            let owner = finding.probe.owner.as_ref()?;
            let (name, decision) = (*by_id.get(owner.0.as_str())?)?;
            let (scope, scope_label) = decision.clone()?;
            Some(OwnerOptOut {
                finding_id: finding.id.clone(),
                owner: name.to_string(),
                reason: OwnerOptOutReason::MutantsSkip,
                scope,
                scope_label,
            })
        })
        .collect()
}

/// One decision per owner, in `owners` order, batched per file through
/// [`decide_in_file`].
fn decide(index: &RustIndex, owners: &[&FunctionFact]) -> Vec<Decision> {
    let mut decisions: Vec<Decision> = vec![None; owners.len()];
    let mut by_file: BTreeMap<&Path, Vec<usize>> = BTreeMap::new();
    for (position, function) in owners.iter().enumerate() {
        by_file
            .entry(function.file.as_path())
            .or_default()
            .push(position);
    }
    let files = index.files();
    for (file, positions) in by_file {
        let in_file: Vec<&FunctionFact> = positions.iter().map(|&p| owners[p]).collect();
        let decided = match files.get(file) {
            Some(data) => decide_in_file(&data.source, data.used_lexical_fallback, &in_file),
            // No file facts: only the owners' own attributes can decide.
            None => decide_in_file("", true, &in_file),
        };
        for (position, decision) in positions.into_iter().zip(decided) {
            decisions[position] = decision;
        }
    }
    decisions
}

/// The one owner opt-out decision, for owners that all live in one file
/// whose text is `source`, in `owners` order. Both the diff-scope findings
/// ([`rust_owner_opt_outs`]) and the repo-scope seam inventory
/// ([`FileOwnerOptOuts`], #14139, #15000) consume it.
///
/// The owner's own attributes decide first; otherwise the innermost
/// enclosing scope that carries a skip decides. The file is parsed only when
/// it was read by the parser and its text spells `mutants`; a lexically read
/// owner has empty `attrs` and its file yields no scopes, so it is never
/// opted out.
fn decide_in_file(
    source: &str,
    used_lexical_fallback: bool,
    owners: &[&FunctionFact],
) -> Vec<Decision> {
    let mut decisions: Vec<Decision> = owners
        .iter()
        .map(|function| {
            attributes_define_mutants_skip(function.attrs.iter().map(String::as_str))
                .then(|| (OwnerOptOutScope::Fn, String::new()))
        })
        .collect();
    if used_lexical_fallback || !source.contains("mutants") {
        return decisions;
    }
    let positions: Vec<usize> = (0..owners.len())
        .filter(|&position| decisions[position].is_none())
        .collect();
    if positions.is_empty() {
        return decisions;
    }
    let wanted: Vec<(&str, usize)> = positions
        .iter()
        .map(|&position| (owners[position].name.as_str(), owners[position].start_line))
        .collect();
    let scopes = enclosing_scopes(source, &wanted);
    for (&position, scopes) in positions.iter().zip(scopes) {
        decisions[position] = scopes.into_iter().flatten().find_map(|scope| {
            attributes_define_mutants_skip(scope.attrs.iter().map(String::as_str)).then(|| {
                (
                    OwnerOptOutScope::from_enclosing(scope.kind),
                    scope.label.clone(),
                )
            })
        });
    }
    decisions
}

/// The repo-scope owner opt-outs of one file's functions (#14139, #15000):
/// the seam inventory builds one per production file and asks it for each
/// seam owner, so a repo seam is withheld exactly when [`decide_in_file`]
/// (the decision `ripr check` applies to diff findings) opts its owner out,
/// whether the owner itself or an enclosing `fn`, `impl`, `trait`, inline
/// module or file carries the skip. The file is parsed at most once.
#[derive(Debug, Default)]
pub(crate) struct FileOwnerOptOuts {
    /// The opted-out functions, by address: the facts are borrowed from the
    /// index for the whole inventory pass, and identity (not name or line)
    /// keeps two same-line functions apart.
    opted_out: HashSet<*const FunctionFact>,
}

impl FileOwnerOptOuts {
    /// Decide every function in `functions`, all from the file whose text is
    /// `source`.
    pub(crate) fn decide<'a>(
        source: &str,
        used_lexical_fallback: bool,
        functions: impl IntoIterator<Item = &'a FunctionFact>,
    ) -> Self {
        let owners: Vec<&FunctionFact> = functions.into_iter().collect();
        let decisions = decide_in_file(source, used_lexical_fallback, &owners);
        let opted_out = owners
            .into_iter()
            .zip(decisions)
            .filter(|(_, decision)| decision.is_some())
            .map(|(function, _)| std::ptr::from_ref(function))
            .collect();
        Self { opted_out }
    }

    /// The opt-out `owner` carries, if any. `owner` must be one of the
    /// functions this was decided over; any other function is not opted out.
    pub(crate) fn reason(&self, owner: &FunctionFact) -> Option<OwnerOptOutReason> {
        self.opted_out
            .contains(&std::ptr::from_ref(owner))
            .then_some(OwnerOptOutReason::MutantsSkip)
    }
}

/// Seams a repo-scope format withheld because their owner opted out
/// (#14139). The count and the withheld seam ids are disclosed beside the
/// format's own counts, which no longer include those seams; the ids let a
/// snapshot comparison tell a withheld seam from a removed one. Nothing
/// withheld renders nothing, so a workspace without the attribute keeps
/// byte-identical repo output.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct RepoOwnerOptOuts {
    /// Ids of the seams removed from the inventory the format renders,
    /// sorted and unique.
    pub(crate) seam_ids: Vec<String>,
    /// The withheld seams' owners (`RepoSeam::owner`, `file::name`), sorted
    /// and unique. A seam id hashes its byte offset, so adding the attribute
    /// line moves the owner's ids; a snapshot comparison matches the owner
    /// instead.
    pub(crate) owners: Vec<String>,
}

/// The nothing-withheld disclosure, for a borrower that collected none.
pub(crate) static NO_REPO_OWNER_OPT_OUTS: RepoOwnerOptOuts = RepoOwnerOptOuts {
    seam_ids: Vec::new(),
    owners: Vec::new(),
};

impl RepoOwnerOptOuts {
    /// Record `seam` when its owner opted out, keeping both lists sorted and
    /// unique. Returns whether it did, so a caller drops exactly what it
    /// discloses.
    pub(crate) fn record(&mut self, seam: &crate::analysis::seams::RepoSeam) -> bool {
        if seam.owner_opt_out().is_none() {
            return false;
        }
        insert_sorted(&mut self.seam_ids, seam.id().as_str());
        insert_sorted(&mut self.owners, seam.owner());
        true
    }

    /// How many seams were withheld.
    pub(crate) fn withheld(&self) -> usize {
        self.seam_ids.len()
    }

    /// Whether nothing was withheld (the format renders no disclosure).
    pub(crate) fn is_empty(&self) -> bool {
        self.seam_ids.is_empty()
    }

    /// The withholding reason. `MutantsSkip` is the only reason a seam
    /// carries today.
    pub(crate) fn reason(&self) -> OwnerOptOutReason {
        OwnerOptOutReason::MutantsSkip
    }
}

fn insert_sorted(values: &mut Vec<String>, value: &str) {
    if let Err(position) = values.binary_search_by(|known| known.as_str().cmp(value)) {
        values.insert(position, value.to_string());
    }
}

/// Remove the entries whose seam owner opted out (the decision recorded on
/// the seam at extraction from [`FileOwnerOptOuts`]) and count them.
/// The one repo-scope withholding call: every `repo-*` format runs its
/// owned inventory through it before rendering, so their counts agree.
pub(crate) fn withhold_repo_owner_opt_outs<T>(
    entries: &mut Vec<T>,
    seam_of: impl Fn(&T) -> &crate::analysis::seams::RepoSeam,
) -> RepoOwnerOptOuts {
    let mut withheld = RepoOwnerOptOuts::default();
    entries.retain(|entry| !withheld.record(seam_of(entry)));
    withheld
}

#[cfg(test)]
mod tests;
