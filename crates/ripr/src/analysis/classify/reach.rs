use super::super::facts::FunctionContainer;
use super::super::rust_index::{FunctionSummary, RustIndex, TestSummary};
use super::related_tests::{is_established_free_function, package_prefix};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::syntax::external_docs::may_include_external_docs;
use crate::analysis::syntax::{closed_local_macros, closed_visible_macros, macro_input_declares};
use crate::domain::{
    CALLEE_ONLY_REACH_PREFIX, Confidence, PROXIMITY_ONLY_REACH_MARKER, RelationReason,
    StageEvidence, StageState,
};
use ra_ap_syntax::AstNode;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// [`reach_evidence_reading_macros`] in a workspace that rebinds no macro,
/// for unit tests.
#[cfg(test)]
pub(in crate::analysis) fn reach_evidence(
    related_tests: &[(&TestSummary, RelationReason)],
    owner_fn: Option<&FunctionSummary>,
    owner_may_be_reached_unseen: impl FnOnce() -> bool,
) -> StageEvidence {
    reach_evidence_with_diff(related_tests, owner_fn, None, owner_may_be_reached_unseen)
}

/// [`reach_evidence`] for a diff run: a test the diff adds or changes is
/// named first in the proximity look-text even when only a name token links
/// it (#8387). Naming only; the reach state and confidence are unchanged.
/// Unit tests only: production callers pass the index's rebinding scan.
#[cfg(test)]
pub(in crate::analysis) fn reach_evidence_with_diff(
    related_tests: &[(&TestSummary, RelationReason)],
    owner_fn: Option<&FunctionSummary>,
    diff_touched: Option<&super::DiffTouchedTests>,
    owner_may_be_reached_unseen: impl FnOnce() -> bool,
) -> StageEvidence {
    reach_evidence_reading_macros(
        related_tests,
        owner_fn,
        diff_touched,
        ProximityMacros(&|_| false, None),
        owner_may_be_reached_unseen,
    )
}

/// Whether the workspace rebinds a macro name, for the proximity macro read
/// of [`reach_evidence_reading_macros`] (#20861): a bare
/// [`LITERAL_BUILTIN_MACROS`] name in a proximity test is transparent only
/// when this answers `false`. With an index, a macro the test's own file
/// defines in full hides no call either (#17339): see [`closed_local_macros`].
#[derive(Clone, Copy)]
pub(in crate::analysis) struct ProximityMacros<'a>(
    pub(in crate::analysis) &'a dyn Fn(&str) -> bool,
    pub(in crate::analysis) Option<&'a RustIndex>,
);

/// Reach evidence for the changed owner. Production callers pass the
/// index's rebinding scan in `macros`.
pub(in crate::analysis) fn reach_evidence_reading_macros(
    related_tests: &[(&TestSummary, RelationReason)],
    owner_fn: Option<&FunctionSummary>,
    diff_touched: Option<&super::DiffTouchedTests>,
    macros: ProximityMacros<'_>,
    owner_may_be_reached_unseen: impl FnOnce() -> bool,
) -> StageEvidence {
    if related_tests.is_empty() {
        return StageEvidence::new(
            StageState::No,
            Confidence::Medium,
            "No static test path found for the changed owner",
        );
    }
    // #3714 round-2 review (devin hDRL2): a `SeamCalleeCall` relation means
    // the test exercises the seam's converted callee — it never invokes the
    // changed owner or its conversion, so the reach summary must not claim
    // owner reach for it. Owner-anchored relations keep the established
    // phrasing; callee-only relations carry their own honest summary (the
    // exposure class stays `weakly_exposed` — the conversion's variant
    // binding remains the typed `wrapper_error_binding_unresolved`
    // limitation per #3700).
    let target = owner_fn.map(|f| f.name.as_str()).unwrap_or("changed owner");
    let owner_anchored: Vec<&TestSummary> = related_tests
        .iter()
        .filter(|(_, reason)| *reason != RelationReason::SeamCalleeCall)
        .map(|(test, _)| *test)
        .collect();
    let callee_only: Vec<&TestSummary> = related_tests
        .iter()
        .filter(|(_, reason)| *reason == RelationReason::SeamCalleeCall)
        .map(|(test, _)| *test)
        .collect();
    // A test that only shares the changed file or a name token with the
    // owner is a suggested location, not evidence that it runs the owner.
    // Treating it as reach let an uncalled function inherit a neighbour's
    // strong assertion and report `exposed`, and treating it as weak reach
    // reported `weakly_exposed` for a function no test calls. Reach is `No`
    // only when nothing could be calling the owner unseen: no source text
    // outside its own definition names it (see
    // `owner_may_be_reached_unseen`) and no proximity test invokes a
    // non-assertion macro whose expansion ripr cannot see (it may call it).
    let owner_is_function = owner_fn.is_some();
    let proximity_only = !owner_anchored.is_empty()
        && related_tests
            .iter()
            .filter(|(_, reason)| *reason != RelationReason::SeamCalleeCall)
            .all(|(_, reason)| !relation_establishes_reach(*reason, owner_is_function));
    if proximity_only {
        let summary = proximity_look_summary(target, related_tests, diff_touched);
        if owner_anchored
            .iter()
            .any(|test| may_call_through_a_macro(test, target, macros))
            || owner_may_be_reached_unseen()
        {
            return StageEvidence::new(StageState::Weak, Confidence::Low, summary);
        }
        return StageEvidence::new(StageState::No, Confidence::Medium, summary);
    }
    // #7003: callee-only relations never invoke the changed owner — the
    // callee summary says so itself — so reporting `Yes` contradicted the
    // evidence in one struct and every `reach.state` consumer inherited the
    // lie (the all-no-path honesty note stayed suppressed, hints claimed a
    // reaching test). `Weak`/`Low` matches the proximity-only branch, which
    // faces the same "no test is seen calling the owner" situation. `No`
    // would be stronger than the evidence: it would fire `reach_ruled_out`
    // (rewriting downstream `Yes` stages to unreached) and demote the class
    // to `no_static_path`, while the tests do exercise the seam's callee.
    if owner_anchored.is_empty() {
        let names = callee_only
            .iter()
            .take(3)
            .map(|t| t.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        return StageEvidence::new(
            StageState::Weak,
            Confidence::Low,
            format!("{CALLEE_ONLY_REACH_PREFIX}: {names}"),
        );
    }
    // Name only the tests whose relation establishes reach: a proximity-only
    // neighbour ranked beside the reaching test must not be named as reaching
    // the owner (#9033).
    let names = related_tests
        .iter()
        .filter(|(_, reason)| relation_establishes_reach(*reason, owner_is_function))
        .take(3)
        .map(|(test, _)| test.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    StageEvidence::new(
        StageState::Yes,
        Confidence::Medium,
        format!("Related tests appear to reach {target}: {names}"),
    )
}

/// Whether `owner` is a method of a trait the workspace does not declare
/// (`Display`, `Add`, `Deref`). The language dispatches those through
/// operators, formatting macros and generic code that never spell the method
/// name, so an owner no test is related to still may run under a test. This
/// is the trait-impl clause of [`owner_may_be_reached_unseen`] on its own,
/// for a caller that must not widen to "named elsewhere".
pub(in crate::analysis) fn owner_runs_through_language_dispatch(
    owner: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    is_trait_impl_method(owner) && !implements_workspace_trait(owner, index)
}

/// The first caller on `chain` that is a method of a trait the workspace
/// does not declare ([`owner_runs_through_language_dispatch`]), by name.
/// A test may run such a method through formatting, operators or generic
/// code without spelling it, so the changed owner below it is not ruled out
/// as unreached.
///
/// `None` when that caller's name (any name, not only the implicit-dispatch
/// list) is shared by two or more production trait impl methods, which
/// covers the RIPR-SPEC-0114 trait-dispatch ambiguity (#11719). That limit
/// names the calling impls but never moves the class off `no_static_path`,
/// since a test formatting another type runs another impl.
pub(in crate::analysis) fn chain_language_dispatch_caller<'c>(
    chain: &'c super::helper_transfer::HelperChain,
    index: &RustIndex,
) -> Option<&'c str> {
    let caller = &chain
        .hops
        .iter()
        .find(|hop| owner_runs_through_language_dispatch(&hop.caller, index))?
        .caller;
    trait_method_name_is_unshared(caller, index).then_some(caller.name.as_str())
}

/// [`chain_language_dispatch_caller`] for an owner whose helper chain holds no
/// such caller (#20999): it stopped before any hop, or it climbs an ordinary
/// caller, while `D::from_str` calls the changed `is_valid` on a local `D`, or
/// two trait methods call it. The first established caller, in
/// index order, that the language may dispatch to and whose name no other
/// production trait impl shares.
pub(in crate::analysis) fn unchained_language_dispatch_caller<'a>(
    owner: &FunctionSummary,
    index: &'a RustIndex,
) -> Option<&'a str> {
    super::helper_transfer::established_callers(owner, index)
        .into_iter()
        .find(|caller| {
            owner_runs_through_language_dispatch(caller, index)
                && trait_method_name_is_unshared(caller, index)
        })
        .map(|caller| caller.name.as_str())
}

/// Whether `caller`'s name belongs to fewer than two production trait impl
/// methods, the #11719 bound [`chain_language_dispatch_caller`] describes.
fn trait_method_name_is_unshared(caller: &FunctionSummary, index: &RustIndex) -> bool {
    let same_name_trait_impls = index
        .functions()
        .iter()
        .filter(|function| {
            function.name == caller.name
                && !function.source_role.is_evidence_role()
                && matches!(
                    function.item.container,
                    crate::analysis::facts::FunctionContainer::TraitImpl { .. }
                )
                && !function.impl_attrs.iter().any(|attr| {
                    crate::analysis::facts::cfg_predicates::attribute_requires_test(attr)
                })
        })
        .count();
    same_name_trait_impls < 2
}

/// Whether a test could run `owner` without any indexed test body calling it
/// by name.
///
/// A trait-impl method runs through operators, formatting macros, `Deref`
/// and generic dispatch that never spell its name (`Money(5).to_string()`
/// calls `Display::fmt`). Any other function is reachable only through
/// something that names it: a caller, a function pointer (`.map(owner)`), a
/// `use .. as` alias, a doctest (including a README pulled in with
/// `#![doc = include_str!(..)]`), or a macro block such as `proptest!`. So
/// when no workspace source names the owner outside its own `fn` line,
/// nothing can reach it; when anything does, reach stays undecided.
///
/// A name inside the owner's own body is not such a source (#10160). Running
/// the owner's body needs the owner to have been entered already, and the
/// entry spells the owner's name outside that body, so `fn get(&self) -> u32
/// { self.inner.get() }` (a call of `Cell::get`, or even real recursion) is no
/// path to `get`. Only parser-backed owners qualify (`item.has_body`: the body
/// is the verbatim `fn`-to-end source slice), and every other naming (a
/// caller, a same-named method elsewhere, a doc, a macro) still keeps reach
/// undecided; a same-named call in a sibling is not told apart from the owner's.
///
/// The trait-impl allowance covers a trait the workspace does not declare
/// (`Display`, `Add`, `Deref`): the language dispatches those without
/// spelling the method. A method of a workspace-declared trait is called
/// only by spelling its name (`step.process(..)`, `Step::process`), so it
/// gets no allowance (#9169): an unnamed one has no path, and tests that
/// merely sit beside it cannot lend it their oracle.
pub(in crate::analysis) fn owner_may_be_reached_unseen(
    owner: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    (is_trait_impl_method(owner) && !implements_workspace_trait(owner, index))
        || named_outside_own_body(
            owner,
            index
                .files()
                .values()
                .map(|file| count_namings_for_owner(&file.source, owner))
                .chain(
                    index
                        .unindexed_fragment_sources
                        .values()
                        .map(|source| count_namings_for_owner(source, owner)),
                )
                .sum::<usize>(),
        )
        || index.files().iter().any(|(path, file)| {
            !index.external_docs_read.contains(path) && file_includes_external_docs(file.data())
        })
        || index.include_fragment_refused_at_head
}

/// Attributes that never make a function callable without a source naming
/// it. Any other attribute on the owner or its `impl` (`no_mangle`,
/// `export_name`, `wasm_bindgen`, `ctor`, `proc_macro*`, `panic_handler`,
/// registration macros, ...) may expose it to a caller ripr cannot see.
const INERT_OWNER_ATTRS: &[&str] = &[
    "inline",
    "must_use",
    "doc",
    "allow",
    "warn",
    "deny",
    "expect",
    "deprecated",
    "cold",
    "track_caller",
    "rustfmt",
];

/// Whether the attribute spelled `path` is one of [`INERT_OWNER_ATTRS`].
pub(super) fn owner_attribute_is_inert(path: &str) -> bool {
    INERT_OWNER_ATTRS.contains(&path)
}

/// Whether `file` is a build script or sits under a `bin` directory: a build
/// or a subprocess runs such code without any source naming it.
pub(in crate::analysis) fn file_is_a_program_entry(file: &std::path::Path) -> bool {
    file.file_name().is_some_and(|name| name == "build.rs")
        || file.components().any(|part| part.as_os_str() == "bin")
}

/// RIPR-SPEC-0219: whether a ruled-out owner may be reported as
/// `(unreferenced in workspace)`. Stricter than
/// [`owner_may_be_reached_unseen`], and fail closed: the owner's file was
/// parsed (not the lexical fallback, which records no attributes), it carries
/// no attribute outside [`INERT_OWNER_ATTRS`], its signature declares no
/// foreign ABI, and its name occurs as a whole word nowhere in the workspace
/// outside its own definition, so a qualified call (`Self::pad(..)`) or any
/// other spelling the naming scan does not model keeps the marker off.
pub(in crate::analysis) fn owner_unreferenced_in_workspace(
    owner: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    if owner.name.is_empty() || owner.name == "main" {
        return false;
    }
    if !attributes_are_inert(owner) {
        return false;
    }
    // `fn r#name` is called as `name(..)` too (#20755).
    let name = owner.name.strip_prefix("r#").unwrap_or(&owner.name);
    let mut own_file_seen = false;
    for file in index.files().values() {
        let own_file = file.path == owner.file;
        if own_file {
            own_file_seen = true;
            if file.used_lexical_fallback {
                return false;
            }
        }
        if !file.source.contains(name) {
            continue;
        }
        let mut signature_open = true;
        for (number, line) in file.source.lines().enumerate() {
            let number = number + 1;
            let inside_own = own_file && (owner.start_line..=owner.end_line).contains(&number);
            if inside_own {
                // A foreign ABI on the signature (`extern "C" fn`) is called
                // from outside Rust.
                if signature_open && line.contains("extern") {
                    return false;
                }
                if line.contains('{') {
                    signature_open = false;
                }
                continue;
            }
            if contains_word(line, name) {
                return false;
            }
        }
    }
    own_file_seen && !skipped_source_names(index, name)
}

/// Whether a Rust file on disk that the index does not hold names `name`
/// (#20863). Discovery skips some paths a `mod` still mounts
/// (`src/generated.rs`, `src/fixtures/mod.rs`, a `// @generated` file, a
/// linked source file), and the code there is compiled. The files are read as
/// text, so one that names the function counts whether or not it is mounted,
/// and an unreadable or oversized tree counts as naming it. An index with no
/// recorded root (hand-built) has no disk to read, and a few-file view
/// defers to its `uncalled_owner_vouch`.
fn skipped_source_names(index: &RustIndex, name: &str) -> bool {
    if index.uncalled_owner_vouch.is_some() {
        return false;
    }
    let Some(root) = index.workspace_root.as_deref() else {
        return false;
    };
    let skipped = index.skipped_rust_sources.get_or_init(|| {
        crate::analysis::facts::skipped_sources::skipped_rust_sources(index, root)
            .map(std::sync::Arc::from)
    });
    match skipped {
        Some(sources) => any_source_names(sources, name),
        None => true,
    }
}

/// Whether a Rust file that discovery skips below `root` now names one of
/// `owners`, functions a stored result calls uncalled, each given with the
/// file that defines it (#20863). Such files are in no cache key, so a stored
/// claim is read against the disk again before it is served.
///
/// No index is at hand here. The claim was true when stored, so no indexed
/// file named an owner outside its own definition; the defining files are
/// therefore the only indexed files a link could repeat with the name in
/// them, and they stand in for the index. Without them a link to the
/// defining file would reject the stored result on every load. Every other
/// indexed file behind a link is read as skipped text here, which is
/// harmless until it carries the walk past its bounds: then the doubt
/// rejects the stored result on each load.
pub(in crate::analysis) fn skipped_source_names_any(
    owners: &[(&str, &std::path::Path)],
    root: &std::path::Path,
) -> bool {
    if owners.is_empty() {
        return false;
    }
    let mut index = RustIndex::default();
    let files: std::collections::BTreeSet<&std::path::Path> = owners
        .iter()
        .map(|(_, file)| file.strip_prefix(root).unwrap_or(file))
        .collect();
    for file in files {
        index.insert_file(file.to_path_buf(), Default::default(), false);
    }
    let Some(sources) = crate::analysis::facts::skipped_sources::skipped_rust_sources(&index, root)
    else {
        return true;
    };
    // One pass over the text, whatever the number of owners: a whole-word
    // match is a maximal identifier run equal to the name.
    let is_ident = |c: char| c.is_alphanumeric() || c == '_';
    let words: std::collections::BTreeSet<&str> = sources
        .iter()
        .flat_map(|source| source.split(|c: char| !is_ident(c)))
        .collect();
    owners.iter().any(|(owner, _)| {
        let name = owner.rsplit("::").next().unwrap_or(owner);
        let name = name.strip_prefix("r#").unwrap_or(name);
        // A Rust identifier may hold a character the split takes for a
        // separator (a combining mark, U+00B7); such a name is never one
        // of the words, so it is searched for the way the claim was made.
        if name.chars().all(is_ident) {
            words.contains(name)
        } else {
            any_source_names(&sources, name)
        }
    })
}

fn any_source_names(sources: &[String], name: &str) -> bool {
    sources
        .iter()
        .any(|source| source.contains(name) && source.lines().any(|line| contains_word(line, name)))
}

/// Whether every attribute on `owner` and on its `impl` is one of
/// [`INERT_OWNER_ATTRS`] or a comment.
pub(super) fn attributes_are_inert(owner: &FunctionSummary) -> bool {
    let inert = |attr: &String| {
        if attr.trim_start().starts_with("//") {
            return true;
        }
        let inner = attr
            .trim()
            .trim_start_matches("#!")
            .trim_start_matches('#')
            .trim_start_matches('[')
            .trim_start();
        let name: String = inner
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == ':')
            .collect();
        INERT_OWNER_ATTRS.contains(&name.as_str())
    };
    owner.attrs.iter().all(inert) && owner.impl_attrs.iter().all(inert)
}

fn contains_word(line: &str, word: &str) -> bool {
    let is_ident = |c: char| crate::analysis::is_name_letter(c) || c == '_';
    line.match_indices(word).any(|(at, _)| {
        !line[..at].chars().next_back().is_some_and(is_ident)
            && !line[at + word.len()..].chars().next().is_some_and(is_ident)
    })
}

/// Whether the workspace names `owner` anywhere but inside its own body, given
/// `total` namings across every source. A body count above the total cannot
/// come from an indexed verbatim body, so it reads as named (fail closed).
fn named_outside_own_body(owner: &FunctionSummary, total: usize) -> bool {
    if owner.name.is_empty() {
        return false;
    }
    let own = if owner.item.has_body {
        count_namings_for_owner(&owner.body, owner)
    } else {
        0
    };
    total.checked_sub(own).is_none_or(|outside| outside > 0)
}

/// [`owner_may_be_reached_unseen`] answered from one scan of the workspace,
/// for callers that ask about many owners (repo seam evidence asks once per
/// owner whose related tests are all proximity).
#[derive(Clone, Debug, Default)]
pub(in crate::analysis) struct UnseenReachNames {
    /// Name of every trait some workspace source declares.
    workspace_traits: HashSet<String>,
    /// Per file, the workspace-trait names it imports from another crate.
    foreign_imports: HashMap<PathBuf, HashSet<String>>,
    /// Per file, the names it imports from a workspace member crate. A
    /// Draft/Fast index holds the changed packages and their dependents, so
    /// a trait declared in a dependency member is not in `workspace_traits`;
    /// the import root names it the workspace's instead (#10061).
    workspace_imports: HashMap<PathBuf, HashSet<String>>,
    /// Crate names of the workspace members.
    workspace_crates: BTreeSet<String>,
    /// Trait names declared in a workspace member's sources, read on demand
    /// the first time a member-rooted trait needs resolving (#10061).
    member_traits: OnceLock<HashSet<String>>,
    /// The workspace member directories those sources live under.
    member_dirs: Vec<PathBuf>,
    /// How often sources name each identifier other than directly after `fn`.
    named: HashMap<String, usize>,
    /// [`Self::named`] restricted to the spellings that can denote a
    /// module-level free function (see [`free_function_namings`]), read for
    /// an established free-function owner.
    named_free: HashMap<String, usize>,
    /// Some file pulls external docs in as doctests.
    external_docs: bool,
    /// See [`RustIndex::include_fragment_refused_at_head`].
    fragment_refused: bool,
}

impl UnseenReachNames {
    pub(in crate::analysis) fn build(index: &RustIndex) -> Self {
        let sources: Vec<&str> = index
            .files()
            .values()
            .map(|file| file.data().source.as_ref())
            .chain(
                index
                    .unindexed_fragment_sources
                    .values()
                    .map(String::as_str),
            )
            .collect();
        // The producer answers external docs from its own clean parse
        // (#13754), so only a file without that answer (lexical fallback,
        // hand-built facts) is parsed here. Those parses are independent and
        // run on the rayon pool; `build` can also be reached from a
        // classification worker (through a `OnceLock` init), where the scans
        // run in line, as `memoize_many` does. Docs whose included files are
        // among `sources` are read like any other text (#21271).
        let external_docs = index.files().iter().any(|(path, file)| {
            file.data().external_docs == Some(true) && !index.external_docs_read.contains(path)
        }) || {
            let unanswered: Vec<(&str, bool)> = index
                .files()
                .values()
                .filter(|file| file.data().external_docs.is_none())
                .map(|file| {
                    (
                        file.data().source.as_ref(),
                        file.data().macro_candidates.is_some(),
                    )
                })
                .collect();
            includes_external_docs_many(&unanswered)
                .into_iter()
                .any(|includes| includes)
        };
        // Each source's tallies are a pure function of its text, and one diff
        // run builds this struct over several overlapping indexes (admission,
        // main, each widened reach index), so the run scope scans each
        // distinct text once and every later build only sums the tallies.
        let mut named: HashMap<String, usize> = HashMap::new();
        let mut named_free: HashMap<String, usize> = HashMap::new();
        for tallies in source_namings_many(&sources) {
            for (name, named_count, free_count) in tallies.iter() {
                add_tally(&mut named, name, named_count);
                add_tally(&mut named_free, name, free_count);
            }
        }
        let workspace_traits = workspace_trait_names(index);
        let workspace_crates = index.workspace_member_crates().clone();
        let import_files: Vec<(&PathBuf, &str)> = index
            .files()
            .iter()
            .map(|(path, file)| (path, file.data().source.as_ref()))
            .collect();
        // The same masked-use scan answers both import questions. Like the
        // name tallies above, it is pure in the source text and the workspace
        // crate set, so the run memo serves overlapping reach indexes instead
        // of masking every file again.
        // The memo key must name every input besides the source. Crate names
        // are already ordered (`BTreeSet`); trait names are not, so sort them
        // before folding them into the same length-prefixed key.
        let mut scan_key = String::new();
        for krate in &workspace_crates {
            scan_key.push_str(&krate.len().to_string());
            scan_key.push(':');
            scan_key.push_str(krate);
            scan_key.push(';');
        }
        scan_key.push('|');
        let mut trait_key: Vec<&str> = workspace_traits.iter().map(String::as_str).collect();
        trait_key.sort_unstable();
        for trait_name in trait_key {
            scan_key.push_str(&trait_name.len().to_string());
            scan_key.push(':');
            scan_key.push_str(trait_name);
            scan_key.push(';');
        }
        let import_queries: Vec<crate::analysis::syntax::run_memo::MemoQuery<'_>> = import_files
            .iter()
            .map(|(_, source)| crate::analysis::syntax::run_memo::MemoQuery {
                discriminator: 0,
                extra: &scan_key,
                source,
            })
            .collect();
        let import_batches = crate::analysis::syntax::run_memo::memoize_many_with(
            crate::analysis::syntax::run_memo::Product::ReachImportNames,
            &import_queries,
            |query| reach_imported_names(query.source, &workspace_crates, &workspace_traits),
        );
        let mut foreign_imports = HashMap::new();
        let mut workspace_imports = HashMap::new();
        for ((path, _), (foreign, workspace)) in import_files.iter().zip(import_batches) {
            let foreign: HashSet<String> = foreign
                .into_iter()
                .filter(|name| workspace_traits.contains(name))
                .collect();
            if !foreign.is_empty() {
                foreign_imports.insert((*path).clone(), foreign);
            }
            let workspace: HashSet<String> = workspace.into_iter().collect();
            if !workspace.is_empty() {
                workspace_imports.insert((*path).clone(), workspace);
            }
        }
        Self {
            workspace_traits,
            foreign_imports,
            workspace_imports,
            workspace_crates,
            member_traits: OnceLock::new(),
            member_dirs: index.workspace_member_dirs.clone(),
            named,
            named_free,
            external_docs,
            fragment_refused: index.include_fragment_refused_at_head,
        }
    }

    fn member_declares(&self, name: &str) -> bool {
        self.member_traits
            .get_or_init(|| member_trait_names(&self.member_dirs))
            .contains(name)
    }

    /// The trait-impl language-dispatch clause of [`Self::may_reach_unseen`],
    /// answered from the same workspace scan. Callers that ask this question
    /// per owner must not fall back to the per-owner file scan when the
    /// shared tables exist.
    pub(in crate::analysis) fn runs_through_language_dispatch(
        &self,
        owner: &FunctionSummary,
    ) -> bool {
        is_trait_impl_method(owner)
            && !implements_trait_in(
                owner,
                &self.workspace_traits,
                &self.workspace_crates,
                &|name| self.member_declares(name),
                &|name| {
                    self.foreign_imports
                        .get(&owner.file)
                        .is_some_and(|imported| imported.contains(name))
                },
                &|name| {
                    self.workspace_imports
                        .get(&owner.file)
                        .is_some_and(|imported| imported.contains(name))
                },
            )
    }

    pub(in crate::analysis) fn may_reach_unseen(&self, owner: &FunctionSummary) -> bool {
        self.runs_through_language_dispatch(owner)
            || self.external_docs
            || self.fragment_refused
            || named_outside_own_body(owner, self.namings_of(owner))
    }

    /// How often sources name `owner` in a spelling that can denote it.
    pub(super) fn namings_of(&self, owner: &FunctionSummary) -> usize {
        if is_established_free_function(owner) {
            self.named_free.get(&owner.name).copied()
        } else {
            self.named.get(&owner.name).copied()
        }
        .unwrap_or(0)
    }

    /// Whether some source that can name a function was not read: docs a file
    /// pulls in, or an include fragment refused at `HEAD`.
    pub(super) fn has_unread_source(&self) -> bool {
        self.external_docs || self.fragment_refused
    }
}

#[cfg(test)]
thread_local! {
    static EXTERNAL_DOCS_PARSE_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(in crate::analysis) fn take_external_docs_parse_count() -> usize {
    EXTERNAL_DOCS_PARSE_COUNT.with(|count| count.replace(0))
}

/// Macro-derived documentation can produce unindexed doctest calls, including
/// external files and names assembled by `concat!` or supplied by `env!`.
#[cfg(test)]
fn includes_external_docs(source: &str) -> bool {
    includes_external_docs_with(source, false)
}

/// [`includes_external_docs`] for a source whose `clean` parse the caller
/// already knows (see [`may_include_external_docs`]).
pub(in crate::analysis) fn includes_external_docs_with(source: &str, clean: bool) -> bool {
    if !may_include_external_docs(source, clean) {
        return false;
    }
    // Pure in the source text, and rescanned for every overlapping index a
    // diff run builds (#5363), so a run scope computes each text once.
    crate::analysis::syntax::run_memo::memoize(
        crate::analysis::syntax::run_memo::Product::ExternalDocs,
        0,
        source,
        || {
            #[cfg(test)]
            EXTERNAL_DOCS_PARSE_COUNT.with(|count| count.set(count.get() + 1));
            external_docs_uncached(source)
        },
    )
}

/// Whether `file` pulls documentation in from outside its text: the answer
/// the producer stored from its clean parse (#13754), or else the gated
/// parse of [`includes_external_docs_with`]. The producer stores macro
/// candidates only for a source it parsed without errors, which is what the
/// text gate may rely on.
pub(in crate::analysis) fn file_includes_external_docs(
    file: &crate::analysis::facts::FileData,
) -> bool {
    file.external_docs.unwrap_or_else(|| {
        includes_external_docs_with(&file.source, file.macro_candidates.is_some())
    })
}

/// [`includes_external_docs_with`] for every `(source, clean)` of a scan, in order. The
/// parses of the texts the run scope has not seen run on the rayon pool
/// (see [`crate::analysis::syntax::run_memo::memoize_many`]); the answers and
/// the memo's contents are those of calling the single form per source.
pub(in crate::analysis) fn includes_external_docs_many(sources: &[(&str, bool)]) -> Vec<bool> {
    let candidates: Vec<&str> = sources
        .iter()
        .filter(|(source, clean)| may_include_external_docs(source, *clean))
        .map(|(source, _)| *source)
        .collect();
    #[cfg(test)]
    let parsed = std::sync::atomic::AtomicUsize::new(0);
    let mut answers = crate::analysis::syntax::run_memo::memoize_many(
        crate::analysis::syntax::run_memo::Product::ExternalDocs,
        &candidates,
        |source| {
            #[cfg(test)]
            parsed.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            external_docs_uncached(source)
        },
    )
    .into_iter();
    // Parses ran on workers, so the owning thread's test counter is credited
    // here, where the single form would have counted them.
    #[cfg(test)]
    EXTERNAL_DOCS_PARSE_COUNT
        .with(|count| count.set(count.get() + parsed.load(std::sync::atomic::Ordering::Relaxed)));
    sources
        .iter()
        .map(|(source, clean)| {
            may_include_external_docs(source, *clean) && answers.next().unwrap_or(true)
        })
        .collect()
}

fn external_docs_uncached(source: &str) -> bool {
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(source) else {
        return true;
    };
    crate::analysis::syntax::external_docs::tree_includes_external_docs(parse.tree().syntax())
}

fn workspace_trait_names(index: &RustIndex) -> HashSet<String> {
    index
        .functions()
        .iter()
        .filter_map(|function| match &function.item.container {
            FunctionContainer::Trait { trait_name } => Some(trait_name.clone()),
            _ => None,
        })
        .collect()
}

fn implements_workspace_trait(owner: &FunctionSummary, index: &RustIndex) -> bool {
    let member_traits = OnceLock::new();
    let source: Option<&str> = index
        .files()
        .get(&owner.file)
        .map(|file| file.data().source.as_ref());
    matches!(owner.item.container, FunctionContainer::TraitImpl { .. })
        && implements_trait_in(
            owner,
            &workspace_trait_names(index),
            index.workspace_member_crates(),
            &|name| {
                member_traits
                    .get_or_init(|| member_trait_names(&index.workspace_member_dirs))
                    .contains(name)
            },
            &|name| {
                source
                    .is_some_and(|source| foreign_imported_names(source).iter().any(|n| n == name))
            },
            &|name| {
                source.is_some_and(|source| {
                    workspace_imported_names(source, index.workspace_member_crates())
                        .iter()
                        .any(|n| n == name)
                })
            },
        )
}

/// Whether `owner` is a method of `impl <Trait> for ..` where `Trait` names
/// one of `traits`: a `crate::`, `self::` or `super::` path (through any
/// modules), or a bare name its file does not import from another crate
/// (`foreign_import`). A bare `Add` after `use std::ops::Add;` and a path
/// through any other root (`fmt::Display`) name a foreign trait even when the
/// workspace declares one of the same name; an unestablished container keeps
/// the foreign-trait reading.
fn implements_trait_in(
    owner: &FunctionSummary,
    traits: &HashSet<String>,
    workspace_crates: &BTreeSet<String>,
    member_declares: &dyn Fn(&str) -> bool,
    foreign_import: &dyn Fn(&str) -> bool,
    workspace_import: &dyn Fn(&str) -> bool,
) -> bool {
    let FunctionContainer::TraitImpl { trait_path, .. } = &owner.item.container else {
        return false;
    };
    let path = trait_path.split('<').next().unwrap_or(trait_path).trim();
    let segments: Vec<&str> = path.split("::").map(str::trim).collect();
    let Some(name) = segments.last().copied() else {
        return false;
    };
    // A trait named through a workspace member crate is the workspace's when
    // some workspace member declares a trait of that name, even if that
    // member's files are not indexed, so its declaration is not in `traits`
    // (#10061). A name no member declares (`pub use std::fmt::Display;` in a
    // member) is a re-exported foreign trait and keeps the dispatch allowance.
    // Not resolved: a glob import, a re-export of a member trait through
    // `crate::`, a trait generated by a macro, or a member that declares a
    // foreign-named trait of its own (read as the workspace's, so credit is
    // only withheld).
    let declared_in_workspace = || traits.contains(name) || member_declares(name);
    match segments.as_slice() {
        [_] => {
            (workspace_import(name) && declared_in_workspace())
                || (traits.contains(name) && !foreign_import(name))
        }
        [root, ..] => {
            (workspace_crates.contains(*root) && declared_in_workspace())
                || (traits.contains(name) && matches!(*root, "crate" | "self" | "super"))
        }
        [] => false,
    }
}

/// Every trait name some `.rs` file under the workspace member directories
/// declares (`trait Name`, with `pub`, `unsafe` or `auto` before it). The
/// source is masked first so a commented or quoted `trait` does not count.
///
/// The walk never enters a directory the workspace walk never enters
/// (`walk_skips_rust_dir`: `fixtures`, `node_modules`, ...). Those files are
/// not analysis subjects, so their bytes are not part of the classified cache
/// key: a `trait` in a compile-fail fixture must not rule reach out, and the
/// walk must not read bytes the key does not cover (#14068).
fn member_trait_names(directories: &[PathBuf]) -> HashSet<String> {
    fn walk(root: &Path, directory: &Path, names: &mut HashSet<String>) {
        let Ok(entries) = crate::analysis::committed_source::read_dir_at(directory) else {
            return;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                let skipped = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| {
                        name.starts_with('.')
                            || crate::analysis::workspace::walk_skips_rust_dir(root, &path)
                    });
                if !skipped {
                    walk(root, &path, names);
                }
            } else if kind.is_file()
                && path.extension().and_then(|extension| extension.to_str()) == Some("rs")
                && let Ok(text) = crate::analysis::committed_source::read_text_at(&path)
            {
                let masked = mask_comments_and_strings(&text);
                let mut tokens = masked
                    .split(|c: char| !(crate::analysis::is_name_letter(c) || c == '_'))
                    .filter(|token| !token.is_empty());
                while let Some(token) = tokens.next() {
                    if token == "trait"
                        && let Some(name) = tokens.next()
                    {
                        names.insert(name.to_string());
                    }
                }
            }
        }
    }
    let mut names = HashSet::new();
    for directory in directories {
        walk(directory, directory, &mut names);
    }
    names
}

/// Identity of what classification reads from workspace members outside the
/// root (#15040): each such member's directory spelling, its `Cargo.toml`
/// bytes (the crate name `workspace_member_crates` takes from it) and the
/// trait names [`member_trait_names`] finds under it. Workspace discovery
/// never walks these directories, so the corpus content hash does not cover
/// them and the classified cache key folds this in instead. `None` when the
/// workspace has no member outside the root, so such a workspace keeps the
/// key it had.
pub(in crate::analysis) fn out_of_root_member_identity(root: &Path) -> Option<String> {
    let mut directories = crate::analysis::facts::out_of_root_member_dirs(root);
    if directories.is_empty() {
        return None;
    }
    directories.sort();
    directories.dedup();
    let mut identity = String::new();
    for directory in directories {
        // The bounded metadata reader, like every other manifest read: a
        // manifest that is not a regular file or is over the metadata ceiling
        // is "unreadable" here, never an unbounded read while keying.
        let manifest = crate::bounded_input::read_metadata_toml(directory.join("Cargo.toml")).ok();
        let mut traits: Vec<String> = member_trait_names(std::slice::from_ref(&directory))
            .into_iter()
            .collect();
        traits.sort();
        identity.push_str(&format!(
            "{}\0{}\0{}\n",
            directory.to_string_lossy(),
            manifest.map_or_else(
                || "manifest_unreadable".to_string(),
                |text| crate::analysis::seam_cache::hash_str(&text),
            ),
            traits.join(","),
        ));
    }
    Some(crate::analysis::seam_cache::hash_str(&identity))
}

/// Each identifier of every `use` item whose path starts outside the
/// workspace (not `crate`, `self` or `super`), so a name imported from
/// `std::ops` or a dependency shows up here. Comments and string and
/// character literals are masked first with the shared lexical masker
/// ([`mask_comments_and_strings`]: nested block comments, raw, byte and C
/// strings, escapes, and lifetimes kept as code), so a `//` or `/*` inside a
/// literal neither hides a later import nor makes a quoted `use` count. Any
/// whitespace may follow `use`; a `use` inside another word (`reuse`,
/// `because use`) advances only past the matched keyword. This is still a
/// text scan, not a parser.
fn foreign_imported_names(source: &str) -> Vec<String> {
    imported_names(source, |root| !matches!(root, "crate" | "self" | "super"))
}

/// Each identifier of every `use` item whose path starts at a workspace member
/// crate in `workspace_crates` (`use rcore::Stream;`), read like
/// [`foreign_imported_names`].
fn workspace_imported_names(source: &str, workspace_crates: &BTreeSet<String>) -> Vec<String> {
    imported_names(source, |root| workspace_crates.contains(root))
}

/// Foreign and workspace-member imports of one source from one masked walk.
/// A workspace-rooted import is also foreign by the foreign scan's rule.
/// `foreign` is filtered to workspace trait names here because the only
/// consumer applies that filter after collecting; skipping the other names
/// avoids one owned string per unrelated import without changing the answer.
fn reach_imported_names(
    source: &str,
    workspace_crates: &BTreeSet<String>,
    workspace_traits: &HashSet<String>,
) -> (Vec<String>, Vec<String>) {
    let mut foreign = Vec::new();
    let mut workspace = Vec::new();
    scan_imported_names(
        source,
        |root| !matches!(root, "crate" | "self" | "super"),
        |root, name| {
            if workspace_crates.contains(root) {
                workspace.push(name.to_string());
            }
            if workspace_traits.contains(name) {
                foreign.push(name.to_string());
            }
        },
    );
    (foreign, workspace)
}

fn imported_names(source: &str, keep_root: impl Fn(&str) -> bool) -> Vec<String> {
    let mut imported = Vec::new();
    scan_imported_names(source, keep_root, |_, name| imported.push(name.to_string()));
    imported
}

fn scan_imported_names(
    source: &str,
    keep_root: impl Fn(&str) -> bool,
    mut visit: impl FnMut(&str, &str),
) {
    let masked = mask_comments_and_strings(source);
    let is_ident = |c: char| crate::analysis::is_name_letter(c) || c == '_';
    let mut from = 0;
    while let Some(found) = masked[from..].find("use") {
        let at = from + found;
        from = at + 3;
        let keyword = masked[..at]
            .chars()
            .next_back()
            .is_none_or(|c| !is_ident(c))
            && masked[from..]
                .chars()
                .next()
                .is_some_and(char::is_whitespace);
        if !keyword {
            continue;
        }
        let end = masked[from..]
            .find(';')
            .map_or(masked.len(), |semicolon| from + semicolon);
        let body = masked[from..end].trim_start();
        let root = body.split(|c: char| !is_ident(c)).next().unwrap_or("");
        if keep_root(root) {
            for name in identifiers_outside_fn_definition(body) {
                visit(root, name);
            }
        }
        from = end;
    }
}

/// How many production caller hops [`owner_tested_through_production_caller`]
/// walks up from the owner before giving up.
const PRODUCTION_CALLER_HOPS: usize = 6;

/// A caller name that more production functions define than this is not
/// followed as a link. Three keeps a small overload family on one path
/// (semver's `matches` on `VersionReq`, `Comparator` and the free helper all
/// lead to `matches_impl`), while a common name such as `new`, `get` or `len`
/// cannot stand in for a path. Measured on the five-crate cargo-mutants
/// corpus (#12900): at 1 and 2 the rule removes 21 and 28 false gaps; at 3 it
/// removes 61 and moves 8 boundary misses on `matches_*` helpers, which the
/// tests do run, to `weakly_exposed`; above 3 it changes 6 more.
const MAX_LINK_DEFINITIONS: usize = 3;

/// Whether a chain of production callers (at most
/// [`PRODUCTION_CALLER_HOPS`] hops) leads from `owner` to a function that a
/// registered test calls by name, directly or through a test-side helper
/// that a registered test calls.
///
/// This is a name-level lookalike of transitive reach: it never establishes
/// reach and never credits an oracle. It only answers whether tests that
/// merely sit near the owner are the whole story. When the owner sits behind
/// a production caller that tests do call (a private helper behind a public
/// entry), a missing assertion on the nearby tests is no evidence that the
/// change goes unnoticed (#12900).
///
/// `CallFact::name` is the bare callee identifier, so a link is matched by
/// name. A caller whose name more than [`MAX_LINK_DEFINITIONS`] production
/// functions define (`new`, `get`, `len`) is not followed: a same-named call
/// could be any of them, and following it would let a common name stand for a
/// real path. A caller no test calls (an unexercised sibling) does not count
/// either. A link must sit in the owner's own workspace package
/// ([`package_prefix`]): a caller in a dependent package is the cross-package
/// wrapper case, which keeps its own transitive-reach limit (#10127).
pub(in crate::analysis) fn owner_tested_through_production_caller(
    owner: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    if owner.name.is_empty() {
        return false;
    }
    // The walk depends on the whole function set, whichever probe paid for
    // the tables, so every probe records that read.
    let _functions = index.functions();
    let links = index
        .call_identity_memos
        .production_caller_links(|| ProductionCallerLinks::build(index));
    let owner_package = package_prefix(&owner.file);
    let mut seen: HashSet<&str> = HashSet::from([owner.name.as_str()]);
    let mut frontier: Vec<&str> = vec![owner.name.as_str()];
    for _ in 0..PRODUCTION_CALLER_HOPS {
        let mut next: Vec<&str> = Vec::new();
        for callee in &frontier {
            for link in links.callers_of(callee) {
                if link.id == owner.id
                    || seen.contains(link.name.as_str())
                    || link.package != owner_package
                {
                    continue;
                }
                seen.insert(link.name.as_str());
                next.push(link.name.as_str());
            }
        }
        if next.is_empty() {
            return false;
        }
        // Whether a test calls a link depends on the whole test set.
        let _tests = index.tests();
        if next.iter().any(|name| links.tested.contains(*name)) {
            return true;
        }
        frontier = next;
    }
    false
}

/// One production function that can be a link of the caller walk: it has a
/// name that at most [`MAX_LINK_DEFINITIONS`] production functions define.
struct ProductionLink {
    id: crate::domain::SymbolId,
    name: String,
    package: Option<String>,
}

/// The whole-index tables [`owner_tested_through_production_caller`] reads.
/// None depends on the owner, so one index builds them once: before, every
/// probe counted every production definition, scanned every test's calls
/// for each candidate link, and derived each function's package from its
/// path on every hop (#19543).
pub(in crate::analysis) struct ProductionCallerLinks {
    links: Vec<ProductionLink>,
    /// Callee name to the positions in `links` of the functions calling it.
    callers: HashMap<String, Vec<usize>>,
    /// Names a registered test calls, directly or through a test-side
    /// helper (one hop) that a registered test calls. A helper no registered
    /// test calls is dead evidence and never counts.
    tested: HashSet<String>,
}

impl ProductionCallerLinks {
    fn build(index: &RustIndex) -> Self {
        use super::super::facts::FunctionSourceRole;
        let functions = index.functions();
        let mut definitions: HashMap<&str, usize> = HashMap::new();
        for function in functions
            .iter()
            .filter(|function| function.source_role == FunctionSourceRole::Production)
        {
            *definitions.entry(function.name.as_str()).or_default() += 1;
        }
        let test_called: HashSet<&str> = index
            .tests()
            .iter()
            .flat_map(|test| test.calls.iter().map(|call| call.name.as_str()))
            .collect();
        let mut tested: HashSet<String> =
            test_called.iter().map(|name| (*name).to_string()).collect();
        let mut packages: HashMap<&Path, Option<String>> = HashMap::new();
        let mut links: Vec<ProductionLink> = Vec::new();
        let mut callers: HashMap<String, Vec<usize>> = HashMap::new();
        for function in functions.iter() {
            let name = function.name.as_str();
            if function.source_role != FunctionSourceRole::Production {
                if !name.is_empty() && test_called.contains(name) {
                    tested.extend(function.calls.iter().map(|call| call.name.clone()));
                }
                continue;
            }
            if name.is_empty() || definitions.get(name).copied().unwrap_or(0) > MAX_LINK_DEFINITIONS
            {
                continue;
            }
            let position = links.len();
            let mut calls_any = false;
            for call in function.calls.iter() {
                let positions = callers.entry(call.name.clone()).or_default();
                if positions.last() != Some(&position) {
                    positions.push(position);
                }
                calls_any = true;
            }
            if calls_any {
                links.push(ProductionLink {
                    id: function.id.clone(),
                    name: function.name.clone(),
                    package: packages
                        .entry(function.file.as_path())
                        .or_insert_with(|| package_prefix(&function.file))
                        .clone(),
                });
            }
        }
        Self {
            links,
            callers,
            tested,
        }
    }

    /// The link functions that call `callee` by name, in index order.
    fn callers_of(&self, callee: &str) -> impl Iterator<Item = &ProductionLink> {
        self.callers
            .get(callee)
            .into_iter()
            .flatten()
            .filter_map(|position| self.links.get(*position))
    }
}

/// Parser-backed owner ids carry their impl segment
/// (`src/lib.rs::impl Display for Money::fmt`).
pub(in crate::analysis) fn is_trait_impl_method(owner: &FunctionSummary) -> bool {
    owner
        .id
        .0
        .split("::impl ")
        .skip(1)
        .any(|segment| segment.contains(" for "))
}

/// Whether `source` contains `name` as a whole identifier anywhere other than
/// directly after the `fn` keyword. Comments and strings count: a doctest or
/// a stringly dispatched call may be what reaches the owner.
pub(in crate::analysis) fn names_identifier_outside_fn_definition(
    source: &str,
    name: &str,
) -> bool {
    !name.is_empty() && identifiers_outside_fn_definition(source).any(|ident| ident == name)
}

/// How many times `source` names `name` as a whole identifier outside a `fn`
/// definition (see [`names_identifier_outside_fn_definition`]), leaving out a
/// comment that cannot run (see [`MentionLine::cannot_run`]).
fn count_identifier_outside_fn_definition(source: &str, name: &str) -> usize {
    if name.is_empty() || !source.contains(name) {
        return 0;
    }
    identifier_namings(source)
        .filter(|(ident, _)| *ident == name)
        .count()
}

/// [`count_identifier_outside_fn_definition`] for the spellings that can
/// reach `owner`: for an established free function only the namings of
/// [`free_function_namings`] count, otherwise every naming does.
pub(super) fn count_namings_for_owner(source: &str, owner: &FunctionSummary) -> usize {
    if !is_established_free_function(owner) {
        return count_identifier_outside_fn_definition(source, &owner.name);
    }
    if owner.name.is_empty() || !source.contains(owner.name.as_str()) {
        return 0;
    }
    free_function_namings(source)
        .filter(|ident| *ident == owner.name)
        .count()
}

/// Whether a mention of `ident` at byte `at` inside a comment or string reads
/// as a reference to a function rather than prose: it is followed by `(`, `)`,
/// `,`, `;`, `}`, `]`, `:` or `as` (a doctest call, fn pointer or
/// `use .. as` alias), or it is the whole path of a quoted string assigned with `=`
/// (`#[serde(default = "kb")]`) or passed to a non-transparent macro
/// (`twice!("kb")`), which names a function by
/// string. `"4.1 kb"` is prose: it has a space before the name. The caller
/// has already left out a mention on a whole-line comment where it cannot run
/// (see [`MentionLine::cannot_run`]); `line` is the line of this one.
fn reference_shaped_outside_code(
    source: &str,
    at: usize,
    ident: &str,
    line: &mut MentionLine,
) -> bool {
    let after = &source[at + ident.len()..];
    let trimmed = after.trim_start();
    if trimmed.starts_with(['(', ')', ',', ';', '}', ']', ':'])
        || trimmed
            .strip_prefix("as")
            .is_some_and(|rest| rest.starts_with(char::is_whitespace))
    {
        return true;
    }
    let path_start = source[..at]
        .trim_end_matches(|c: char| crate::analysis::is_name_letter(c) || c == '_' || c == ':')
        .len();
    if !after.starts_with('"') {
        return false;
    }
    let Some(before_quote) = source[..path_start].strip_suffix('"') else {
        return false;
    };
    // `default = "kb"`, `with = "m::kb"`: a path assigned by an attribute.
    if before_quote.trim_end().ends_with('=') {
        return true;
    }
    // A whole-string path passed to a macro (`twice!("kb")`) may dispatch by
    // name; only a transparent macro (`assert_eq!("kb", ..)`, `format!`) takes
    // the quoted word as a label. Without a macro on the line it is a label.
    let Some(bang) = line.last_macro_before(source, before_quote.len()) else {
        return false;
    };
    let macro_name = source[..bang]
        .trim_end_matches(|c: char| crate::analysis::is_name_letter(c) || c == '_')
        .len();
    !TRANSPARENT_TEST_MACROS.contains(&&source[macro_name..bang])
}

/// What the readings of one mention need of its line, kept for the next one.
/// Mentions come in source order, so each line is read a fixed number of times
/// however many names stand on it.
#[derive(Default)]
struct MentionLine {
    /// The line's bytes in the source, without its newline.
    range: std::ops::Range<usize>,
    kind: MentionLineKind,
    /// How far the search for macro calls has come, and the last ones found.
    macros_read_to: usize,
    last_paren_macro: Option<usize>,
    last_bracket_macro: Option<usize>,
}

#[derive(Clone, Copy, Default)]
enum MentionLineKind {
    #[default]
    Other,
    Doc,
    /// A line that starts with a plain `//`. A mention that starts at or
    /// before this byte cannot run.
    Comment(usize),
}

impl MentionLine {
    /// Whether byte `at` of `source`, a mention the mask places outside code,
    /// sits on a whole-line comment where it cannot run (#19141):
    ///
    /// - on a line that starts with a plain `//` (`////` included), when no
    ///   `*/`, `"` or `\` stands between that `//` and the mention and the line
    ///   above does not end in a `\`. The line may be a real line comment, or a line
    ///   of a block doc comment or doc string, where it is doctest text. There a
    ///   line starts in code, in a block comment or in a string: in code the
    ///   `//` comments out the rest of the line, and the other two need a `*/`
    ///   or a quote before the mention to end (`/* c\n// */ kb();`). In a doc
    ///   string a `\` can spell either by escape, and a `\` line continuation
    ///   would glue the `//` to other text.
    /// - on a `///` or `//!` doc line, only when one backtick opens the path the
    ///   mention ends (`` `kb()` ``, `` [`crate::kb()`] ``). A backtick is not a
    ///   Rust token, so a name written directly after one is never code that
    ///   compiles, whether the line is prose, sits inside a fenced or indented
    ///   doctest, or is joined to a doc block this scan cannot see (an inner doc,
    ///   a `#[doc = ..]` attribute, a macro). Nothing about the surrounding doc
    ///   block is read, so nothing about it can be misread.
    ///
    /// Fail closed: a doc-line mention with no backtick before it (prose such as
    /// `See kb() for details` as much as a doctest call), a double backtick, a
    /// trailing comment after code, a block-comment line and a string line that
    /// do not start with `//` answer `false`, so the mention keeps counting as a
    /// naming. The line is read by its text alone, so a `//` line of a string
    /// literal is read as Rust even when something that is not Rust consumes
    /// the string.
    fn cannot_run(&mut self, source: &str, at: usize) -> bool {
        self.move_to(source, at);
        match self.kind {
            MentionLineKind::Other => false,
            MentionLineKind::Comment(until) => at <= until,
            MentionLineKind::Doc => {
                let before_path = source[self.range.start..at].trim_end_matches(|c: char| {
                    crate::analysis::is_name_letter(c) || c == '_' || c == ':'
                });
                before_path.ends_with('`') && !before_path.ends_with("``")
            }
        }
    }

    /// Read the line that holds byte `at`, unless it is this one.
    fn move_to(&mut self, source: &str, at: usize) {
        if !self.range.is_empty() && self.range.contains(&at) {
            return;
        }
        // From the last line's end, so that a long line is not read again.
        let from = if self.range.end <= at {
            self.range.end
        } else {
            0
        };
        let start = source[from..at]
            .rfind('\n')
            .map_or(from, |newline| from + newline + 1);
        let end = source[at..]
            .find('\n')
            .map_or(source.len(), |newline| at + newline);
        let line = &source[start..end];
        let continued = source[..start]
            .trim_end_matches(['\n', '\r'])
            .ends_with('\\');
        let kind = if doc_line_text(line).is_some() {
            MentionLineKind::Doc
        } else if line.trim_start().starts_with("//") && !continued {
            // The first `"`, `\` or whole `*/` may turn the rest into code.
            let until = [
                line.find(['"', '\\']),
                line.find("*/").map(|close| close + 1),
            ];
            MentionLineKind::Comment(
                start + until.into_iter().flatten().min().unwrap_or(line.len()),
            )
        } else {
            MentionLineKind::Other
        };
        *self = Self {
            range: start..end,
            kind,
            macros_read_to: start,
            last_paren_macro: None,
            last_bracket_macro: None,
        };
    }

    /// Where the last `!(` that ends by byte `to` stands on this line, or else
    /// the last `![`.
    fn last_macro_before(&mut self, source: &str, to: usize) -> Option<usize> {
        for (offset, pair) in source.as_bytes()[..to]
            .get(self.macros_read_to..)
            .unwrap_or_default()
            .windows(2)
            .enumerate()
        {
            match pair {
                b"!(" => self.last_paren_macro = Some(self.macros_read_to + offset),
                b"![" => self.last_bracket_macro = Some(self.macros_read_to + offset),
                _ => {}
            }
        }
        // The last byte may start a pair that the next mention completes.
        self.macros_read_to = self.macros_read_to.max(to.saturating_sub(1));
        self.last_paren_macro.or(self.last_bracket_macro)
    }
}

/// The text after the `///` or `//!` marker when `line` is a doc-comment
/// line (`////` is a plain comment).
fn doc_line_text(line: &str) -> Option<&str> {
    let line = line.trim_start();
    if let Some(text) = line.strip_prefix("//!") {
        return Some(text);
    }
    line.strip_prefix("///")
        .filter(|text| !text.starts_with('/'))
}

/// One source's identifier tallies for [`UnseenReachNames`]: how often it
/// names each identifier outside a `fn` definition, and how often a spelling
/// can denote a module-level free function.
///
/// The run memo keeps one per workspace source for the whole run, so the
/// distinct names are packed into one buffer instead of one `String` per
/// name per map: two `HashMap<String, usize>` per file held about 94 MB at
/// `check` peak on ripr-swarm (#13703).
#[derive(Debug, Default, PartialEq, Eq)]
struct SourceNamings {
    /// Every distinct name, concatenated in sorted order.
    names: Box<str>,
    tallies: Box<[NameTally]>,
}

/// A name's end offset in [`SourceNamings::names`] (it starts where the
/// previous name ends) and its two counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct NameTally {
    end: u32,
    named: u32,
    free: u32,
}

impl SourceNamings {
    /// `(name, named count, free count)` for every distinct name.
    fn iter(&self) -> impl Iterator<Item = (&str, usize, usize)> + '_ {
        let mut start = 0usize;
        self.tallies.iter().filter_map(move |tally| {
            let end = tally.end as usize;
            let name = self.names.get(start..end);
            start = end;
            Some((name?, tally.named as usize, tally.free as usize))
        })
    }
}

fn scan_source_namings(source: &str) -> SourceNamings {
    let mut counts: HashMap<&str, (u32, u32)> = HashMap::new();
    for (name, can_name_free_function) in identifier_namings(source) {
        let (named, free) = counts.entry(name).or_default();
        *named = named.saturating_add(1);
        *free = free.saturating_add(u32::from(can_name_free_function));
    }
    let mut entries: Vec<_> = counts.into_iter().collect();
    entries.sort_unstable_by_key(|&(name, _)| name);
    let mut names = String::with_capacity(entries.iter().map(|(name, _)| name.len()).sum());
    let mut tallies = Vec::with_capacity(entries.len());
    for (name, (named, free)) in entries {
        names.push_str(name);
        tallies.push(NameTally {
            end: u32::try_from(names.len()).unwrap_or(u32::MAX),
            named,
            free,
        });
    }
    SourceNamings {
        names: names.into_boxed_str(),
        tallies: tallies.into_boxed_slice(),
    }
}

fn add_tally(total: &mut HashMap<String, usize>, name: &str, count: usize) {
    if count == 0 {
        return;
    }
    match total.get_mut(name) {
        Some(sum) => *sum += count,
        None => {
            total.insert(name.to_string(), count);
        }
    }
}

#[cfg(test)]
thread_local! {
    static IDENTIFIER_WALKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static SOURCE_NAMINGS_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Sources [`source_namings_many`] scanned on this thread's behalf since the
/// last call (the scans run on pool workers; the owning thread is credited).
#[cfg(test)]
pub(in crate::analysis) fn take_source_namings_scans() -> usize {
    SOURCE_NAMINGS_SCANS.with(|count| count.replace(0))
}

/// [`scan_source_namings`] for every source, in order. Inside a run scope the
/// texts the scope has not seen scan on the rayon pool and are stored for the
/// next index build of the run (see
/// [`crate::analysis::syntax::run_memo::memoize_many`]); outside a scope every
/// source scans, as before.
fn source_namings_many(sources: &[&str]) -> Vec<std::sync::Arc<SourceNamings>> {
    #[cfg(test)]
    let scanned = std::sync::atomic::AtomicUsize::new(0);
    let tallies = crate::analysis::syntax::run_memo::memoize_many(
        crate::analysis::syntax::run_memo::Product::SourceNamings,
        sources,
        |source| {
            #[cfg(test)]
            scanned.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            std::sync::Arc::new(scan_source_namings(source))
        },
    );
    #[cfg(test)]
    SOURCE_NAMINGS_SCANS
        .with(|count| count.set(count.get() + scanned.load(std::sync::atomic::Ordering::Relaxed)));
    tallies
}

/// The identifiers of `source` (see [`identifiers_outside_fn_definition`])
/// spelled so that they can denote a module-level free function.
///
/// A receiver selection (`ByteSize::kb(..)` is a path through a type, `x.kb()`
/// a method) cannot name a free `kb`, so the many same-named associated
/// functions of a crate do not keep its free helper "reachable unseen"
/// (#13080). Code is judged by [`name_may_denote_free_function_at`] on the
/// masked source. A mention inside a comment or string (a doctest, a stringly
/// dispatch) stays a naming only when it is spelled like a reference rather
/// than prose (see [`reference_shaped_outside_code`]), and the same qualifier
/// rule holds, evaluated on the raw text.
fn free_function_namings(source: &str) -> impl Iterator<Item = &str> {
    identifier_namings(source).filter_map(|(name, free)| free.then_some(name))
}

/// Classify each occurrence while its original byte offset is available. A
/// mention in a comment that cannot run names no caller of any function
/// (#19141, #21271), so it is left out.
fn identifier_namings(source: &str) -> impl Iterator<Item = (&str, bool)> {
    let masked = mask_comments_and_strings(source);
    let mut line = MentionLine::default();
    identifiers_outside_fn_definition(source).filter_map(move |ident| {
        let at = ident.as_ptr() as usize - source.as_ptr() as usize;
        let in_code = masked.get(at..at + ident.len()) == Some(ident);
        if !in_code && line.cannot_run(source, at) {
            return None;
        }
        let free = super::related_tests::name_may_denote_free_function_at(source, at, ident)
            && (in_code || reference_shaped_outside_code(source, at, ident, &mut line));
        Some((ident, free))
    })
}

/// Each whole identifier in `source` (a Unicode alphanumeric or `_` run, so
/// a non-ASCII owner name such as `café` is one identifier, not an ASCII
/// fragment) that does not sit directly after the `fn` keyword.
fn identifiers_outside_fn_definition(source: &str) -> impl Iterator<Item = &str> {
    #[cfg(test)]
    IDENTIFIER_WALKS.with(|walks| walks.set(walks.get() + 1));
    let is_ident = |c: char| crate::analysis::is_name_letter(c) || c == '_';
    let mut start = 0;
    std::iter::from_fn(move || {
        while start < source.len() {
            let Some(first) = source[start..].chars().next() else {
                break;
            };
            if !is_ident(first) {
                start += first.len_utf8();
                continue;
            }
            let begin = start;
            while let Some(next) = source[start..].chars().next() {
                if !is_ident(next) {
                    break;
                }
                start += next.len_utf8();
            }
            let before = source[..begin]
                .strip_suffix("r#")
                .unwrap_or(&source[..begin]);
            let is_fn_definition = before
                .trim_end()
                .strip_suffix("fn")
                .is_some_and(|prefix| !prefix.chars().last().is_some_and(is_ident));
            if !is_fn_definition {
                return Some(&source[begin..start]);
            }
        }
        None
    })
}

/// Macros whose expansion never calls a user function by itself; any other
/// macro invocation in a test body may hide a call to the changed owner.
const TRANSPARENT_TEST_MACROS: &[&str] = &[
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "assert_matches",
    "matches",
    "vec",
    "format",
    "print",
    "println",
    "eprint",
    "eprintln",
    "write",
    "writeln",
    "panic",
    "todo",
    "unimplemented",
    "unreachable",
    "dbg",
    "concat",
    "stringify",
    "include_str",
    "env",
];

/// Compiler built-ins that expand to a literal and call nothing (#20861).
/// They are transparent only through [`invokes_unestablished_macro`], which
/// checks that the workspace does not rebind the name.
const LITERAL_BUILTIN_MACROS: &[&str] = &[
    "cfg",
    "line",
    "column",
    "file",
    "module_path",
    "option_env",
    "include_bytes",
];

/// True when `body` invokes a macro (`name!(`, `name![`, `name! {`) outside
/// [`TRANSPARENT_TEST_MACROS`]. Text inside string literals counts too, which
/// only keeps reach uncertain.
pub(in crate::analysis) fn invokes_opaque_macro(body: &str) -> bool {
    invoked_macro_names(body).any(|(name, _)| !TRANSPARENT_TEST_MACROS.contains(&name))
}

/// Whether `test` invokes a macro that may hide a call of `owner`: one that neither
/// [`invokes_unestablished_macro`] accepts nor a definition the test's file
/// sees spells in full.
fn may_call_through_a_macro(test: &TestSummary, owner: &str, macros: ProximityMacros<'_>) -> bool {
    if !invokes_unestablished_macro(&test.body, macros.0) {
        return false;
    }
    let Some(index) = macros.1 else {
        return true;
    };
    let Some(file) = index.files().get(&test.file) else {
        return true;
    };
    // An unread item macro elsewhere (`quickcheck! { .. }` in `tests/`) could
    // bind any name, but only where the test can see it.
    let rebound = |name: &str| {
        (macros.0)(name)
            && super::activation::macro_names_rebound_for(index, &[name], std::iter::once(test))
    };
    if !invokes_unestablished_macro(&test.body, &rebound) {
        return false;
    }
    let source = &file.data().source;
    if macro_input_declares(source, owner) {
        return true;
    }
    let closed = closed_local_macros(source, TRANSPARENT_TEST_MACROS);
    if !closed.is_empty() && !invokes_macro_outside(&test.body, &rebound, &closed) {
        return false;
    }
    // #21279: a macro the file sees from its crate's other files hides
    // nothing either.
    let closed = index
        .call_identity_memos
        .closed_macros(index, &test.file, |visibility| {
            closed_visible_macros(
                source,
                &visibility.imported_macros(&test.file),
                visibility.declaring_sources(&test.file).as_deref(),
                TRANSPARENT_TEST_MACROS,
            )
        });
    closed.is_empty() || invokes_macro_outside(&test.body, &rebound, &closed)
}

/// [`invokes_opaque_macro`] that also reads a [`LITERAL_BUILTIN_MACROS`]
/// name as transparent, but only bare and only when `rebound` reports no
/// workspace binding of it (#20861): a user `macro_rules! cfg` may expand to
/// a call of anything, and a path-qualified `my::cfg!` may name a user
/// macro. [`TRANSPARENT_TEST_MACROS`] keep their unguarded reading: the
/// rebinding scan counts `use alloc::{format, ..}` as a binding, so guarding
/// them would withhold reach from ordinary `no_std` test modules.
pub(in crate::analysis) fn invokes_unestablished_macro(
    body: &str,
    rebound: &dyn Fn(&str) -> bool,
) -> bool {
    invokes_macro_outside(body, rebound, &BTreeSet::new())
}

/// [`invokes_unestablished_macro`] that reads a name in `closed` as
/// transparent too.
fn invokes_macro_outside(
    body: &str,
    rebound: &dyn Fn(&str) -> bool,
    closed: &BTreeSet<String>,
) -> bool {
    let mut lexer_settles = false;
    let text_unestablished = invoked_macro_names(body).any(|(name, qualified)| {
        if TRANSPARENT_TEST_MACROS.contains(&name) {
            return false;
        }
        if closed.contains(name) {
            lexer_settles = true;
            return qualified;
        }
        lexer_settles |= LITERAL_BUILTIN_MACROS.contains(&name);
        !LITERAL_BUILTIN_MACROS.contains(&name) || qualified || rebound(name)
    });
    // The text scan only proposes a literal builtin or a closed macro. The
    // lexer settles each invocation's whole name and path (#20997 review): `écfg!` and
    // `a·cfg!` are other identifiers, `r#cfg!` is a raw name, and a comment
    // or invisible mark after `::` still leaves the call path-qualified.
    text_unestablished
        || (lexer_settles
            && lexed_macro_invocations(body).any(|(name, qualified)| {
                !TRANSPARENT_TEST_MACROS.contains(&name.as_str())
                    && (qualified || !closed.contains(&name))
                    && (!LITERAL_BUILTIN_MACROS.contains(&name.as_str())
                        || qualified
                        || rebound(&name))
            }))
}

/// Each macro invocation in `body` as rust-analyzer's lexer reads it: an
/// identifier, then `!`, then an opening delimiter, with comments and
/// whitespace between tokens skipped. The name is the identifier's whole
/// text (a raw `r#cfg` keeps its prefix, so it matches no listed name), and
/// the flag says whether a `::` path precedes it. Invocations inside another
/// macro's token tree are read too.
fn lexed_macro_invocations(body: &str) -> impl Iterator<Item = (String, bool)> {
    use ra_ap_syntax::{SyntaxKind, T};
    let tokens: Vec<_> = ra_ap_syntax::SourceFile::parse(body, ra_ap_syntax::Edition::CURRENT)
        .syntax_node()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .map(|token| (token.kind(), token.text().to_string()))
        .collect();
    let invocations: Vec<(String, bool)> = tokens
        .iter()
        .enumerate()
        .filter_map(|(at, (kind, _))| {
            if *kind != T![!] || at == 0 {
                return None;
            }
            let opens = tokens
                .get(at + 1)
                .is_some_and(|(next, _)| matches!(next, T!['('] | T!['['] | T!['{']));
            let (name_kind, name) = &tokens[at - 1];
            if !opens || *name_kind != SyntaxKind::IDENT {
                return None;
            }
            // Inside another macro's arguments `::` arrives as two `:` tokens
            // (`assert!(dep:: /* c */ cfg!(unix))`). One `:` is a field value
            // or a type (`on: cfg!(unix)`), so it qualifies nothing (#21613).
            let before = |back: usize| at.checked_sub(back).map(|at| tokens[at].0);
            let qualified = match before(2) {
                Some(T![:]) => before(3) == Some(T![:]),
                Some(kind) => matches!(kind, T![::] | T![#] | T![$] | T![.]),
                None => false,
            };
            Some((name.clone(), qualified))
        })
        .collect();
    invocations.into_iter()
}

/// The name of each macro invocation (`name!(`, `name![`, `name! {`) in
/// `body`, as spelled before the `!`, and whether a `::` path qualifies it;
/// a path-qualified call yields its last segment. A `tokio::join!` is left out.
fn invoked_macro_names(body: &str) -> impl Iterator<Item = (&str, bool)> {
    let bytes = body.as_bytes();
    bytes.iter().enumerate().filter_map(move |(bang, byte)| {
        if *byte != b'!' {
            return None;
        }
        let opener = bytes[bang + 1..]
            .iter()
            .find(|next| !next.is_ascii_whitespace());
        if !matches!(opener, Some(b'(' | b'[' | b'{')) {
            return None;
        }
        // Step past the whole separator: `→assert!(` must not slice inside
        // the arrow.
        let start = body[..bang]
            .char_indices()
            .rev()
            .find(|(_, c)| !(crate::analysis::is_name_letter(c) || *c == '_'))
            .map_or(0, |(index, c)| index + c.len_utf8());
        let name = &body[start..bang];
        // `tokio::join!(..)` polls its operands and runs nothing else.
        let polls = match name {
            "join" | "try_join" => ends_with_crate_path(&body[..start], "tokio"),
            "assert_ready" => ends_with_crate_path(&body[..start], "tokio_test"),
            _ => false,
        };
        let qualified = body[..start].trim_end().ends_with("::");
        (!name.is_empty() && !polls).then_some((name, qualified))
    })
}

/// #20595: whether `text` ends with `krate::` at the root of a path. A macro
/// spelled so (`tokio::join!`, `tokio_test::assert_ready!`) polls its operands
/// and runs nothing else.
fn ends_with_crate_path(text: &str, krate: &str) -> bool {
    let root = text
        .strip_suffix("::")
        .and_then(|path| path.strip_suffix(krate));
    root.is_some_and(|before| {
        !before.ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
            && before
                .strip_suffix("::")
                .unwrap_or(before)
                .chars()
                .next_back()
                .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_' && c != ':')
    })
}

/// Reach-stage look-text for proximity-only relations.
///
/// File and module neighbours may still be named. A `weak_token_substring`
/// match is not a place to look (#8387): naming it sent readers to unrelated
/// `next`/`fold`/`visit` tests while the author-added test stayed unmentioned.
/// A test the diff itself adds or changes is the exception: the author wrote
/// it for this change, so it is named first whatever links it.
fn proximity_look_summary(
    target: &str,
    related_tests: &[(&TestSummary, RelationReason)],
    diff_touched: Option<&super::DiffTouchedTests>,
) -> String {
    let touched = |test: &TestSummary| {
        diff_touched.is_some_and(|touched| touched.touches(&test.file, test.start_line))
    };
    let eligible = related_tests
        .iter()
        .filter(|(_, reason)| *reason != RelationReason::SeamCalleeCall);
    let names = eligible
        .clone()
        .filter(|(test, _)| touched(test))
        .chain(eligible.filter(|(test, reason)| {
            !touched(test) && *reason != RelationReason::WeakTokenSubstring
        }))
        .take(3)
        .map(|(test, _)| test.name.as_str())
        .collect::<Vec<_>>();
    if names.is_empty() {
        format!("No test is seen calling {target}{PROXIMITY_ONLY_REACH_MARKER}a name token")
    } else {
        format!(
            "No test is seen calling {target}{PROXIMITY_ONLY_REACH_MARKER}its file or a name token: {}",
            names.join(", ")
        )
    }
}

/// Whether a relation by itself is evidence that the test runs a seam's
/// owner, shared by diff-mode reach and repo-mode seam reach (#5335). The
/// rule lives on [`RelationReason::establishes_reach`] so the classifier's
/// miss reasons and the verdict corpus read the same answer (#7531).
pub(in crate::analysis) fn relation_establishes_reach(
    reason: RelationReason,
    owner_is_function: bool,
) -> bool {
    reason.establishes_reach(owner_is_function)
}

/// Relations that come from file or name proximity alone
/// ([`RelationReason::is_proximity_only`]).
pub(in crate::analysis) fn is_proximity_only(reason: RelationReason) -> bool {
    reason.is_proximity_only()
}

#[cfg(test)]
mod tests;
