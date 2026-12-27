use super::facts::RUST_SOURCE_NOT_UTF8_REASON;
#[cfg(test)]
use super::facts::RustIncludeLimitation;
use crate::config::OraclePolicy;
#[cfg(test)]
use crate::domain::{OracleKind, OracleStrength};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

#[cfg(test)]
pub(crate) use super::extract::contains_macro_invocation;
pub(crate) use super::extract::{
    LazyDecls, OracleTextShape, classify_assertion, classify_assertion_with,
    err_return_guard_oracles, extract_assertions, extract_assertions_in, extract_call_facts,
    extract_identifier_tokens, extract_line_scanned_oracles, extract_literal_facts,
    extract_literals, extract_return_facts, guarded_result_match_scan_with_shadow_authority,
    has_oracle_text_shape, is_inequality_assertion, is_inline_unwrap_err_error_assertion,
    is_unwrap_err_bound_error_assertion, unwrap_err_bound_variables, without_unfilled_expected,
    without_unfilled_expected_parts,
};
use super::facts::ModulePathTarget;
pub(crate) use super::facts::SecondaryPassGuard;
#[cfg(test)]
pub(crate) use super::facts::build_index_from_loaded_files_with_cache_and_test_harnesses;
#[cfg(test)]
pub(crate) use super::facts::reuse_cached_index_with_loaded_files;
pub(crate) use super::facts::validated_file_wide_harness_targets;
#[cfg(test)]
pub use super::facts::{CallFact, FileFacts, LiteralFact, ReturnFact};
pub use super::facts::{
    FileFactsView, FunctionFact, FunctionSummary, OracleFact, ProbeShapeFact, ProbeShapeKind,
    RustIndex, SharedFactSlice, SourceText, TestFact, TestSummary, build_index,
    build_index_with_test_harnesses,
};
pub(crate) use super::facts::{
    build_analysis_index_from_loaded_files, build_index_from_paths_with_cache_and_test_harnesses,
    build_index_from_paths_with_cache_and_test_harnesses_and_consumed, reuse_cached_index_in_run,
};
#[cfg(test)]
use super::syntax::LexicalRustSyntaxAdapter;
pub use super::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter, SyntaxNodeFact, TextRange};

pub(crate) fn lexical_fallback_files(index: &RustIndex) -> Vec<PathBuf> {
    let mut files = index
        .files()
        .values()
        .filter(|facts| facts.used_lexical_fallback)
        .map(|facts| facts.path.clone())
        .collect::<Vec<_>>();
    files.sort_unstable();
    files
}

pub(crate) fn lexical_fallback_disclosure_for_files(files: &[PathBuf]) -> Option<String> {
    if files.is_empty() {
        return None;
    }
    let mut displayed = files
        .iter()
        .map(|path| escaped_path_display(path))
        .collect::<Vec<_>>();
    displayed.sort_unstable();
    Some(format!(
        "ripr: lexical fallback was used for {} Rust file(s): {}; repo seam inventory may under-credit these files because lexical fallback emits no probe shapes.",
        displayed.len(),
        displayed.join(", ")
    ))
}

fn escaped_path_display(path: &Path) -> String {
    let mut displayed = String::new();
    for character in path.to_string_lossy().chars() {
        match character {
            '\n' => displayed.push_str("\\n"),
            '\r' => displayed.push_str("\\r"),
            '\t' => displayed.push_str("\\t"),
            '\u{1b}' => displayed.push_str("\\x1b"),
            character if character.is_control() => {
                displayed.push_str(&format!("\\u{{{:04x}}}", character as u32));
            }
            character => displayed.push(character),
        }
    }
    // Bidi and other invisible formatting characters pass the control check
    // above but still reorder what the reader sees.
    crate::terminal_text::terminal_safe(displayed)
}

/// A Rust file a typed static limit declined to parse (`rust_nesting_budget`
/// or `rust_source_not_utf8`). Lexical fallback read it instead, so it yields
/// no probe shapes and its tests and seams are under-credited (#4511, #9308).
/// Plain syntax errors take the same fallback but are not typed refusals and
/// are not listed here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DeclinedRustFile {
    pub(crate) path: PathBuf,
    pub(crate) reason: String,
}

/// Declined files among the indexed lexical-fallback files, sorted by path.
pub(crate) fn declined_rust_files(index: &RustIndex) -> Vec<DeclinedRustFile> {
    lexical_fallback_files(index)
        .into_iter()
        .filter_map(|path| {
            if index.non_utf8_sources.contains(&path) {
                return Some(DeclinedRustFile {
                    path,
                    reason: RUST_SOURCE_NOT_UTF8_REASON.to_string(),
                });
            }
            let facts = index.files().values().find(|facts| facts.path == path)?;
            let reason = super::syntax::rust_nesting_refusal(&facts.source)?;
            Some(DeclinedRustFile { path, reason })
        })
        .collect()
}

/// Same declined files for a classified-seam cache hit, which stores only the
/// fallback paths. Each file is re-read under `root` so a warm run names the
/// same typed reasons as the cold run.
pub(crate) fn declined_rust_files_at(root: &Path, files: &[PathBuf]) -> Vec<DeclinedRustFile> {
    files
        .iter()
        .filter_map(|path| {
            let bytes = std::fs::read(root.join(path)).ok()?;
            let source = super::facts::rust_source_text(&bytes);
            let reason = if source.not_utf8 {
                RUST_SOURCE_NOT_UTF8_REASON.to_string()
            } else {
                super::syntax::rust_nesting_refusal(&source.text)?
            };
            Some(DeclinedRustFile {
                path: path.clone(),
                reason,
            })
        })
        .collect()
}

/// Returns a stable disclosure when indexed Rust files used lexical fallback.
/// A file the Rust nesting budget refused also gets its typed
/// `rust_nesting_budget` reason, recomputed from the indexed source, and a
/// file that is not UTF-8 gets `rust_source_not_utf8`.
pub(crate) fn lexical_fallback_disclosure(index: &RustIndex) -> Option<String> {
    let files = lexical_fallback_files(index);
    let disclosure = lexical_fallback_disclosure_for_files(&files)?;
    Some(with_declined_reasons(
        disclosure,
        declined_rust_files(index),
    ))
}

/// Same disclosure for a classified-seam cache hit, which stores only the
/// fallback paths. Each fallback file is re-read under `root` so a warm run
/// names the same typed reasons as the cold run.
pub(crate) fn lexical_fallback_disclosure_at(root: &Path, files: &[PathBuf]) -> Option<String> {
    let disclosure = lexical_fallback_disclosure_for_files(files)?;
    Some(with_declined_reasons(
        disclosure,
        declined_rust_files_at(root, files),
    ))
}

fn with_declined_reasons(mut disclosure: String, declined: Vec<DeclinedRustFile>) -> String {
    for file in declined {
        disclosure.push_str(&format!(
            "\nripr: {}: {}",
            escaped_path_display(&file.path),
            file.reason
        ));
    }
    disclosure
}

pub(crate) fn compilation_unit_path(index: &RustIndex, file: &Path) -> PathBuf {
    super::facts::compilation_unit_path_from_parents(&index.include_parents, file)
}

pub(crate) fn include_resolution_disclosure(index: &RustIndex) -> Option<String> {
    if index.include_limitations.is_empty() {
        return None;
    }
    let details = index
        .include_limitations
        .iter()
        .map(|limitation| {
            format!(
                "{}:{}:{}",
                escaped_path_display(&limitation.parent),
                limitation.line,
                limitation.reason_code
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    Some(format!(
        "ripr: {} Rust include boundary limitation(s): {details}; affected compilation-unit relations remain fail-closed. {ANALYSIS_LIMIT_ORIENTATION}",
        index.include_limitations.len()
    ))
}

/// Concrete next step appended when a file has more than one claiming parent
/// module (`rust_module_ambiguous_parent`).
const MODULE_AMBIGUOUS_PARENT_NEXT_STEP: &str = "rust_module_ambiguous_parent means more than one parent `mod` item (or both `<name>.rs` and `<name>/mod.rs`) claims a listed file, so ripr cannot pick one module context for it. This can be a valid layout (for example one file declared from several modules of different compilation units that ripr cannot tell apart); no change is needed if it builds. Mutually exclusive `#[cfg(X)]` / `#[cfg(not(X))]` declarations of one module, and one file declared by several distinct Cargo target roots (benches, examples, bins, integration tests), are generally not reported. To give ripr one owner, declare the file from a single parent `mod` item; a shared `tests/<name>/mod.rs` helper needs the same `mod <name>;` declaration, with the same `#[cfg(test)]` gating, in every integration test.";

/// Closing sentence of [`module_composition_disclosure`] (#4378) and
/// [`include_resolution_disclosure`].
const ANALYSIS_LIMIT_ORIENTATION: &str = "This is an analysis-limit note about indexed context, not a finding: no action is needed unless evidence you expected from a listed file is missing.";

/// Returns a stable disclosure when Rust module composition failed closed
/// (#3533): a file whose composed context chain could not be resolved
/// (ambiguous ownership, cycle or depth bound, context conflict), or a
/// `mod` declaration whose target is a typed unknown (dynamic or
/// conditionally introduced `#[path]`). Without this, module-side stop
/// reasons were invisible outside the per-file provenance while include-side
/// limitations were disclosed.
///
/// The index can span the whole workspace (`--mode deep|ready`), so the named
/// files are often ones the analyzed diff never touched. The closing sentence
/// orients a first-time reader without narrowing what is disclosed (#4378).
pub(crate) fn module_composition_disclosure(index: &RustIndex) -> Option<String> {
    let mut details = BTreeSet::new();
    let mut count = 0usize;
    for (file, facts) in index.files().iter() {
        if let Some(reason) = &facts.role_provenance.earliest_unresolved_reason
            && reason.starts_with("rust_module_")
        {
            details.insert(format!("{}:{reason}", escaped_path_display(file)));
            count += 1;
        }
        for declaration in &facts.module_declarations {
            if declaration.path_target == ModulePathTarget::Unknown {
                let inserted = details.insert(format!(
                    "{}:{}:rust_module_unresolved_target",
                    escaped_path_display(file),
                    declaration.line
                ));
                if inserted {
                    count += 1;
                }
            }
        }
    }
    if count == 0 {
        return None;
    }
    let next_step = if details
        .iter()
        .any(|detail| detail.ends_with(":rust_module_ambiguous_parent"))
    {
        format!(" {MODULE_AMBIGUOUS_PARENT_NEXT_STEP}")
    } else {
        String::new()
    };
    // Bound the listed files so a large workspace does not bury the command's
    // own result under a wall of paths; the count keeps the total honest.
    const MAX_LISTED_DETAILS: usize = 3;
    let total = details.len();
    let mut listed = details
        .into_iter()
        .take(MAX_LISTED_DETAILS)
        .collect::<Vec<_>>()
        .join(", ");
    if total > MAX_LISTED_DETAILS {
        listed.push_str(&format!(", and {} more", total - MAX_LISTED_DETAILS));
    }
    Some(format!(
        "ripr: {count} Rust module composition limitation(s): {listed}; affected module contexts remain fail-closed. {ANALYSIS_LIMIT_ORIENTATION}{next_step}"
    ))
}

/// Index-level analysis-limit families that one command run prints at most
/// once (#14700).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum IndexLimitFamily {
    IncludeBoundary,
    ModuleComposition,
}

type DisclosedFamilies = std::sync::Arc<std::sync::Mutex<BTreeSet<IndexLimitFamily>>>;

thread_local! {
    static INDEX_DISCLOSURE_RUN: std::cell::RefCell<Option<IndexDisclosureRun>> =
        const { std::cell::RefCell::new(None) };
}

/// Run-scoped record of which index-level analysis-limit families a command
/// already printed (#14700).
///
/// One `ripr check` can index the workspace more than once: the diff
/// analysis builds its index, and on a cold run the scoped seam inventory
/// builds another over a different file set. Each used to print its own
/// include-boundary and module-composition notes, so a cold run printed both
/// families twice with different counts while a warm run (inventory reused)
/// printed them once. Inside a run, the first index to disclose a family
/// owns it and later indexes stay silent. Outside a run (LSP, MCP, `rerun`
/// and other commands that do not open one) every index keeps printing, so
/// those surfaces are unchanged.
#[derive(Clone, Default)]
pub(crate) struct IndexDisclosureRun(DisclosedFamilies);

impl IndexDisclosureRun {
    /// The run installed on this thread, so a worker thread can share it.
    pub(crate) fn current() -> Option<Self> {
        INDEX_DISCLOSURE_RUN.with(|run| run.borrow().clone())
    }

    /// Runs `work` with this run installed on the current thread, restoring
    /// whatever was installed before, also when `work` unwinds.
    pub(crate) fn scope<T>(&self, work: impl FnOnce() -> T) -> T {
        struct Restore(Option<IndexDisclosureRun>);
        impl Drop for Restore {
            fn drop(&mut self) {
                let previous = self.0.take();
                INDEX_DISCLOSURE_RUN.with(|run| *run.borrow_mut() = previous);
            }
        }
        let previous = INDEX_DISCLOSURE_RUN.with(|run| run.borrow_mut().replace(self.clone()));
        let _restore = Restore(previous);
        work()
    }

    /// Whether `self` and `other` are the same run, for tests that check a
    /// run crosses a thread boundary.
    #[cfg(test)]
    pub(crate) fn is_same_run(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }

    fn admit(&self, family: IndexLimitFamily) -> bool {
        match self.0.lock() {
            Ok(mut disclosed) => disclosed.insert(family),
            Err(poisoned) => poisoned.into_inner().insert(family),
        }
    }
}

fn admit_index_limit_family(family: IndexLimitFamily) -> bool {
    IndexDisclosureRun::current().is_none_or(|run| run.admit(family))
}

/// The include-boundary and module-composition notes for `index` that the
/// current run has not printed yet, in print order. Outside a run this is
/// every note the index carries.
pub(crate) fn index_limit_disclosures(index: &RustIndex) -> Vec<String> {
    let mut disclosures = Vec::new();
    if let Some(disclosure) = include_resolution_disclosure(index)
        && admit_index_limit_family(IndexLimitFamily::IncludeBoundary)
    {
        disclosures.push(disclosure);
    }
    if let Some(disclosure) = module_composition_disclosure(index)
        && admit_index_limit_family(IndexLimitFamily::ModuleComposition)
    {
        disclosures.push(disclosure);
    }
    disclosures
}

/// Prints [`index_limit_disclosures`] on stderr.
pub(crate) fn eprint_index_limit_disclosures(index: &RustIndex) {
    for disclosure in index_limit_disclosures(index) {
        eprintln!("{disclosure}");
    }
}

pub(crate) fn apply_oracle_policy(index: &mut RustIndex, policy: &OraclePolicy) {
    if !policy.has_overlays() {
        index.for_each_test_mut(|test| {
            apply_oracle_policy_to_assertions(&mut test.assertions, policy);
        });
        return;
    }
    index.for_each_test_mut(|test| {
        let resolved = policy.resolved_for_path(&test.file);
        apply_oracle_policy_to_assertions(&mut test.assertions, &resolved);
    });
}

fn apply_oracle_policy_to_assertions(assertions: &mut [OracleFact], policy: &OraclePolicy) {
    for assertion in assertions {
        assertion.strength = policy.strength_for_kind(&assertion.kind, assertion.strength.clone());
    }
}

#[cfg(test)]
pub(in crate::analysis) fn summarize_file(path: PathBuf, text: String) -> FileFacts {
    match RaRustSyntaxAdapter.summarize_file(&path, &text) {
        Ok(facts) => facts,
        Err(_) => {
            let mut facts = super::syntax::lexical::summarize_file_lexically(path, text);
            facts.used_lexical_fallback = true;
            facts
        }
    }
}

// The shared-start guard observes the work inside the sort, group searches and
// suffix predicates. Other twin fixtures can exercise different relations.
#[cfg(test)]
thread_local! {
    static TWIN_WORK: std::cell::Cell<Option<TwinWork>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct TwinWork {
    pub(crate) sort_keys: usize,
    pub(crate) visits: usize,
    pub(crate) suffix_chars: usize,
}

#[cfg(test)]
pub(crate) fn twin_work_start() {
    TWIN_WORK.set(Some(TwinWork::default()));
}
#[cfg(test)]
pub(crate) fn twin_work_finish() -> TwinWork {
    TWIN_WORK.replace(None).unwrap_or_default()
}

macro_rules! twin_work {
    ($field:ident) => {
        #[cfg(test)]
        TWIN_WORK.with(|counter| {
            if let Some(mut work) = counter.get() {
                work.$field += 1;
                counter.set(Some(work));
            }
        });
    };
}

/// For each shape of one file, whether it is an ErrorPath twin of another
/// ErrorPath shape for the same error behavior, so repository inventory
/// keeps one of them (#6914). Indexes match `shapes`.
///
/// The parser keeps both shapes because diff synthesis needs each one: a
/// change to only the `return` line of a multi-line `return Err(X)` reaches
/// the error path through the `return` span, and a change to only the
/// constructor line through the `Err(X)` span. Inventory keeps the
/// constructor and drops:
/// - the `return` wrapped around it (`return Err(X)`, `return (Err(X))`,
///   `return Err(X).context(..)`);
/// - the payload call inside an `Err(..)` (`Err(Error::X(off))`);
/// - a call wrapping it as an argument (`Poll::Ready(Err(X))`,
///   `pick(s, Err(A), Err(B))`, `wrap(Error::X(1))`).
///
/// The relation reads source bytes between the two spans, never `text`,
/// which is a trimmed display snippet. Both relations pair a shape with an
/// ErrorPath from the next start group inside it, because the source
/// between them is only `return`, a callee and parentheses, where no other
/// shape can start. The text before the inner shape is then the same for
/// every pair of two adjacent groups, so it is read once per group pair, and
/// each shape searches the other group by end byte. Comparing every pair
/// would be quadratic on generated files with many error paths or deep
/// chains that share a start. Spans end on character boundaries, as parser
/// spans do; a span ending inside a character never pairs.
pub(crate) fn error_path_twins(shapes: &[ProbeShapeFact], source: &str) -> Vec<bool> {
    let mut twins = vec![false; shapes.len()];
    let mut errors: Vec<(usize, &ProbeShapeFact)> = shapes
        .iter()
        .enumerate()
        .filter(|(_, shape)| shape.kind == ProbeShapeKind::ErrorPath)
        .collect();
    errors.sort_by_key(|(_, shape)| {
        twin_work!(sort_keys);
        (shape.start_byte, shape.end_byte)
    });
    let groups: Vec<_> = errors
        .chunk_by(|(_, a), (_, b)| a.start_byte == b.start_byte)
        .collect();
    // Whether a group's call only wraps an `Err(..)`, so the call around it
    // wraps that error too (`Ok(Poll::Ready(Err(X)))`). Pairs run from the
    // last group back so the inner group is settled first.
    let mut wraps_err = vec![false; groups.len()];
    for at in (1..groups.len()).rev() {
        let (Some(outers), Some(inners)) = (groups.get(at - 1), groups.get(at)) else {
            continue;
        };
        let (Some((_, outer)), Some((_, inner))) = (outers.first(), inners.first()) else {
            continue;
        };
        let Some(prefix) = source.get(outer.start_byte()..inner.start_byte()) else {
            continue;
        };
        let inner_is_err = wraps_err.get(at).copied().unwrap_or(false)
            || source
                .get(inner.start_byte()..)
                .is_some_and(err_call_opening_at_start);
        if is_return_prefix(prefix) {
            mark_returns(outers, inners, inner_is_err, source, &mut twins);
        }
        if let Some(opening) = err_call_opening(prefix) {
            mark_payloads(outers, inners, opening, source, &mut twins);
        }
        if wraps_argument(prefix, inner_is_err)
            && mark_wrappers(outers, inners, source, &mut twins)
            && inner_is_err
            && let Some(wraps) = wraps_err.get_mut(at - 1)
        {
            *wraps = true;
        }
    }
    twins
}

/// Marks the call in `outers` that holds the inner shape: the prefix check
/// already placed the inner group in the call's argument list (#6938). Only
/// the shortest outer that contains it is the call; a longer shape from the
/// same start (`wrap(Err(X)).map_err(..)` as a tail) adds behavior and stays.
/// The inner shape must be the whole argument: in
/// `Ok(wrap(Err(E)).map_err(convert))` the argument converts the error, so
/// `Ok(..)` stays too. Returns whether a call was marked.
fn mark_wrappers(
    outers: &[(usize, &ProbeShapeFact)],
    inners: &[(usize, &ProbeShapeFact)],
    source: &str,
    twins: &mut [bool],
) -> bool {
    let Some((_, inner)) = inners.first() else {
        return false;
    };
    let first = outers.partition_point(|(_, outer)| outer.end_byte < inner.end_byte);
    let Some(&(_, call)) = outers.get(first) else {
        return false;
    };
    let whole_argument = source
        .get(inner.end_byte()..call.end_byte())
        .is_some_and(|suffix| suffix.trim_start().starts_with([',', ')']));
    if !whole_argument {
        return false;
    }
    for &(outer_index, outer) in outers.get(first..).unwrap_or_default() {
        if outer.end_byte != call.end_byte {
            break;
        }
        if let Some(twin) = twins.get_mut(outer_index) {
            *twin = true;
        }
    }
    true
}

/// `prefix` opens a call whose argument list reaches the inner shape at the
/// top level: `Poll::Ready(`, `Ok(`, `pick(s, `, `wrap(` (#6938). The inner
/// error constructor carries the error, so the wrapping call is its twin.
///
/// Inside `Err(..)` the payload rule applies instead. A capitalised callee
/// (`Error::Bad(Error::Inner(1))`) builds its own error around the inner one
/// and stays, as does a function on a type (`io::Error::new(kind, ..)`,
/// `Error::wrap(..)`), unless the inner shape is an `Err(..)` that the callee
/// only wraps (`Poll::Ready(Err(X))`). Only known pure wrappers count:
/// any other capitalised callee (`Error::Outer(Err(..))`,
/// `Self::Outer(Err(..))`, `Outer(Err(..))`) may build an error around the
/// `Err(..)` and stays. A prefix with a quote or a `/` may
/// hide a delimiter in a literal or comment, so it keeps both shapes. An
/// `Err(..)` inside a macro argument before the inner shape has no shape of
/// its own, so `wrap(vec![Err(A)], Err(B))` keeps only `Err(B)`.
fn wraps_argument(prefix: &str, inner_is_err: bool) -> bool {
    let Some((callee, arguments)) = prefix.split_once('(') else {
        return false;
    };
    let callee = callee.trim();
    // `f::<T>(..)`: drop the turbofish before reading the path.
    let path = match callee.find("::<") {
        Some(turbofish) if callee.ends_with('>') => callee.get(..turbofish).unwrap_or(callee),
        _ => callee,
    };
    // `return (..)` is a parenthesised value, not a call; the return rule
    // owns it.
    let is_path = !path.is_empty()
        && path != "return"
        && !path.starts_with(|c: char| c.is_ascii_digit())
        && path
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == ':');
    let name = path.rsplit("::").next().unwrap_or(path);
    let builds_error = path
        .split("::")
        .any(|segment| segment.starts_with(char::is_uppercase));
    if !is_path || name == "Err" || (builds_error && !(inner_is_err && pure_wrapper(path))) {
        return false;
    }
    let mut depth = 0_usize;
    for c in arguments.chars() {
        match c {
            '"' | '\'' | '/' => return false,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                let Some(outer) = depth.checked_sub(1) else {
                    return false;
                };
                depth = outer;
            }
            _ => {}
        }
    }
    let before = arguments.trim_end();
    depth == 0 && (before.is_empty() || before.ends_with(','))
}

/// A capitalised callee that only carries its argument: `Ok`, `Some`,
/// `Poll::Ready`, `Box::new` and the like.
fn pure_wrapper(path: &str) -> bool {
    // A bare `Ready` may be an imported variant of the user's own enum.
    const WRAPPERS: [&str; 9] = [
        "Ok",
        "Some",
        "Poll::Ready",
        "std::task::Poll::Ready",
        "core::task::Poll::Ready",
        "Box::new",
        "Rc::new",
        "Arc::new",
        "Cow::Owned",
    ];
    WRAPPERS.contains(&path)
}

/// `text` starts with an `Err(` or `Err::<T, E>(` call.
fn err_call_opening_at_start(text: &str) -> bool {
    let Some(rest) = text.strip_prefix("Err") else {
        return false;
    };
    let rest = rest.trim_start();
    rest.starts_with('(') || rest.starts_with("::<")
}

/// Marks each `return` in `outers` around the inner shape that ends last
/// inside it, when only closing parentheses follow that shape, or a method
/// chain on it when it is an `Err(..)` (`return Err(X).context(..)`, #6935).
/// The constructor is then the innermost receiver, so its own seam carries
/// the error. Any chain that may convert or replace the error
/// (`return Err(A).map_err(|_| Error::B)`, `.or_else(..)`, an unknown
/// method) has no shape of its own and keeps the return. A chain on any other error shape
/// (`return load(Error::A).map_err(Error::Io)`) adds a conversion and keeps
/// its seam, as does a `return x.map_err(..)` with no inner shape.
fn mark_returns(
    outers: &[(usize, &ProbeShapeFact)],
    inners: &[(usize, &ProbeShapeFact)],
    inner_is_err: bool,
    source: &str,
    twins: &mut [bool],
) {
    for &(outer_index, outer) in outers {
        let inside = inners.partition_point(|(_, inner)| {
            twin_work!(visits);
            inner.end_byte <= outer.end_byte
        });
        let Some(&(_, inner)) = inside.checked_sub(1).and_then(|last| inners.get(last)) else {
            continue;
        };
        let closes = source
            .get(inner.end_byte()..outer.end_byte())
            .is_some_and(|suffix| {
                let rest = suffix.trim_start_matches(|c: char| {
                    twin_work!(suffix_chars);
                    c == ')' || c.is_whitespace()
                });
                // `..` after the constructor is a range, not a method chain.
                rest.is_empty()
                    || (inner_is_err
                        && rest.starts_with('.')
                        && !rest.starts_with("..")
                        && keeps_error(rest))
            });
        if closes && let Some(twin) = twins.get_mut(outer_index) {
            *twin = true;
        }
    }
}

/// A method chain that only annotates or inspects the error it is called
/// on: every top-level method is one of `context`, `with_context`,
/// `wrap_err`, `wrap_err_with`, `attach`, `attach_printable`,
/// `inspect_err`, `inspect` or `into`. Any other method may replace the
/// error (`map_err`, `or_else`, `unwrap_or_else`, an extension trait), so
/// the chain fails closed and the `return` keeps its seam. Arguments are
/// skipped; a comment, a char literal, a lifetime or a raw string fails
/// closed.
fn keeps_error(chain: &str) -> bool {
    const KEEPS: [&str; 9] = [
        "context",
        "with_context",
        "wrap_err",
        "wrap_err_with",
        "attach",
        "attach_printable",
        "inspect_err",
        "inspect",
        "into",
    ];
    let mut depth = 0_usize;
    let mut chars = chain.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        match c {
            '"' => {
                // Skip the string literal, escapes included. An unclosed
                // string fails closed.
                let mut closed = false;
                while let Some((_, c)) = chars.next() {
                    match c {
                        '\\' => {
                            chars.next();
                        }
                        '"' => {
                            closed = true;
                            break;
                        }
                        _ => {}
                    }
                }
                if !closed {
                    return false;
                }
            }
            // A raw string (`r#"..."#`) may hold unescaped quotes.
            '#' => return false,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            // A comment may hide a delimiter or a method; a lifetime or
            // char literal may hide a quote.
            '/' => return false,
            '\'' => return false,
            '.' if depth == 0 => {
                let name: String = chain
                    .get(at + 1..)
                    .unwrap_or_default()
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_')
                    .collect();
                if !KEEPS.contains(&name.as_str()) {
                    return false;
                }
            }
            _ => {}
        }
    }
    true
}

/// Marks each payload in `inners` that some `Err(..)` in `outers` closes
/// right after it. Outers are tried from the nearest end outward and the
/// walk stops once the suffix holds anything but the expected closers,
/// because a later end only adds bytes.
fn mark_payloads(
    outers: &[(usize, &ProbeShapeFact)],
    inners: &[(usize, &ProbeShapeFact)],
    opening: usize,
    source: &str,
    twins: &mut [bool],
) {
    for &(inner_index, inner) in inners {
        let first = outers.partition_point(|(_, outer)| {
            twin_work!(visits);
            outer.end_byte < inner.end_byte
        });
        for (_, outer) in outers.get(first..).unwrap_or_default() {
            twin_work!(visits);
            let Some(suffix) = source.get(inner.end_byte()..outer.end_byte()) else {
                break;
            };
            match err_call_closing(suffix, opening) {
                Closing::Exact => {
                    if let Some(twin) = twins.get_mut(inner_index) {
                        *twin = true;
                    }
                    break;
                }
                Closing::Short => {}
                Closing::Past => break,
            }
        }
    }
}

/// `return` (and parentheses) is all that precedes the inner shape.
fn is_return_prefix(prefix: &str) -> bool {
    prefix.trim_end_matches(|c: char| c == '(' || c.is_whitespace()) == "return"
}

/// The number of opening parentheses after an `Err` callee that is all that
/// precedes the inner shape, as in `Err(` or `Err::<T, E>((`.
fn err_call_opening(prefix: &str) -> Option<usize> {
    let mut callee = prefix.trim_end();
    let mut opening = 0_usize;
    while let Some(before) = callee.strip_suffix('(') {
        callee = before.trim_end();
        opening += 1;
    }
    // `Err::<T, E>(..)`: drop the turbofish before reading the name.
    let callee = match callee.rfind("::<") {
        Some(turbofish) if callee.ends_with('>') => callee.get(..turbofish).unwrap_or(callee),
        _ => callee,
    };
    let named_err = callee
        .rsplit(|c: char| !(c.is_alphanumeric() || c == '_'))
        .next()
        .is_some_and(|name| name == "Err");
    (opening > 0 && named_err).then_some(opening)
}

enum Closing {
    /// The suffix closes exactly the `Err(` parentheses.
    Exact,
    /// Only closers so far, but too few of them.
    Short,
    /// Something else, or too many closers.
    Past,
}

/// Whether `suffix` closes `opening` parentheses, ignoring whitespace and
/// one leading comma (rustfmt's vertical layout leaves `Err(\n    payload,\n)`).
fn err_call_closing(suffix: &str, opening: usize) -> Closing {
    let mut closers = suffix
        .chars()
        .filter(|c| {
            twin_work!(suffix_chars);
            !c.is_whitespace()
        })
        .peekable();
    closers.next_if_eq(&',');
    let mut count = 0_usize;
    for c in closers {
        if c != ')' || count == opening {
            return Closing::Past;
        }
        count += 1;
    }
    if count == opening {
        Closing::Exact
    } else {
        Closing::Short
    }
}

pub fn find_owner_function<'a>(
    index: &'a RustIndex,
    file: &Path,
    line: usize,
) -> Option<&'a FunctionSummary> {
    find_file_facts(index, file)?
        .functions
        .iter()
        .filter(|f| f.start_line <= line && line <= f.end_line)
        .max_by_key(|f| f.start_line)
}

/// `find_owner_function` for many lines of one file.
///
/// The plain lookup scans every function in the file, so resolving every
/// probe shape of a file with n functions costs O(n^2): on a generated
/// 200k-function file seam inventory alone outlasted pilot's 270s budget,
/// with no cancellation checkpoint inside. This sorts the functions once and walks
/// back from the last one starting at or before the line, stopping once no
/// earlier function reaches that far. Answers are identical, including the
/// tie rule: among containing functions with the latest start, the one
/// listed last wins, as with `max_by_key`.
pub(crate) struct FileOwnerLookup<'a> {
    /// Functions ordered by (start_line, position in the file's list).
    by_start: Vec<&'a FunctionSummary>,
    /// `reach[i]`: the largest end_line among `by_start[..=i]`.
    reach: Vec<usize>,
    source: Option<std::sync::Arc<str>>,
    by_byte_start: Vec<SpanOwner<'a>>,
    byte_reach: Vec<usize>,
    unplaced_evidence: Vec<std::ops::RangeInclusive<usize>>,
}

struct SpanOwner<'a> {
    range: std::ops::Range<usize>,
    function: &'a FunctionSummary,
    evidence: bool,
    ambiguous: bool,
}

impl<'a> FileOwnerLookup<'a> {
    pub(crate) fn new(functions: impl IntoIterator<Item = &'a FunctionSummary>) -> Self {
        // A stable sort keeps list order inside one start line.
        let mut by_start: Vec<&FunctionSummary> = functions.into_iter().collect();
        by_start.sort_by_key(|function| function.start_line);
        let reach = by_start
            .iter()
            .scan(0, |reach, function| {
                *reach = (*reach).max(function.end_line);
                Some(*reach)
            })
            .collect();
        Self {
            by_start,
            reach,
            source: None,
            by_byte_start: Vec::new(),
            byte_reach: Vec::new(),
            unplaced_evidence: Vec::new(),
        }
    }

    /// Prepare exact ownership once per file, using the parser's existing
    /// shared function-body spans. Evidence ancestry is independent of the
    /// innermost function's own role: a local helper inside a test is evidence.
    pub(crate) fn with_source(
        functions: impl IntoIterator<Item = &'a FunctionSummary>,
        source: &std::sync::Arc<str>,
    ) -> Self {
        let mut lookup = Self::new(functions);
        for function in lookup.by_start.iter().filter(|function| {
            function.source_role.is_evidence_role() && function.body.range_in(source).is_none()
        }) {
            if let Some(previous) = lookup.unplaced_evidence.last_mut()
                && function.start_line <= previous.end().saturating_add(1)
            {
                *previous = *previous.start()..=(*previous.end()).max(function.end_line);
            } else {
                lookup
                    .unplaced_evidence
                    .push(function.start_line..=function.end_line);
            }
        }
        lookup.by_byte_start = lookup
            .by_start
            .iter()
            .filter_map(|function| {
                Some(SpanOwner {
                    range: function.body.range_in(source)?,
                    function,
                    evidence: function.source_role.is_evidence_role(),
                    ambiguous: false,
                })
            })
            .collect();
        lookup
            .by_byte_start
            .sort_by_key(|owner| (owner.range.start, std::cmp::Reverse(owner.range.end)));
        let mut enclosing: Vec<usize> = Vec::new();
        for current in 0..lookup.by_byte_start.len() {
            let range = lookup.by_byte_start[current].range.clone();
            while enclosing
                .last()
                .is_some_and(|&outer| lookup.by_byte_start[outer].range.end <= range.start)
            {
                enclosing.pop();
            }
            if let Some(&outer) = enclosing.last() {
                let parent = &lookup.by_byte_start[outer];
                let ambiguous =
                    parent.ambiguous || parent.range == range || parent.range.end < range.end;
                let evidence = parent.evidence;
                lookup.by_byte_start[current].ambiguous = ambiguous;
                lookup.by_byte_start[current].evidence |= evidence;
                if lookup.by_byte_start[outer].range == range {
                    lookup.by_byte_start[outer].ambiguous = true;
                }
            }
            enclosing.push(current);
        }
        lookup.byte_reach = lookup
            .by_byte_start
            .iter()
            .scan(0, |reach, owner| {
                *reach = (*reach).max(owner.range.end);
                Some(*reach)
            })
            .collect();
        lookup.source = Some(std::sync::Arc::clone(source));
        lookup
    }

    /// A production owner of the whole shape, excluding evidence ancestors.
    /// Half-open byte ranges distinguish siblings on the same physical line.
    pub(crate) fn production_owner_for_shape(
        &self,
        shape: &ProbeShapeFact,
    ) -> Option<&'a FunctionSummary> {
        let uncertain_after = self
            .unplaced_evidence
            .partition_point(|range| *range.start() <= shape.end_line());
        if uncertain_after > 0
            && *self.unplaced_evidence[uncertain_after - 1].end() >= shape.start_line()
        {
            return None;
        }
        if let Some(owner) = self.span_owner(shape.start_byte(), shape.end_byte()) {
            return (!owner.evidence && !owner.ambiguous).then_some(owner.function);
        }

        // Lexical/synthetic facts may lack attached spans. Keep their unique
        // line owner, but never substitute it for a known mismatching span or
        // choose between same-line definitions without coordinate authority.
        let after = self
            .by_start
            .partition_point(|function| function.start_line <= shape.start_line());
        let mut candidates = (0..after)
            .rev()
            .take_while(|&i| self.reach[i] >= shape.start_line())
            .map(|i| self.by_start[i])
            .filter(|function| shape.start_line() <= function.end_line);
        let function = candidates.next()?;
        if candidates.next().is_some()
            || function.source_role.is_evidence_role()
            || self
                .source
                .as_ref()
                .is_some_and(|source| function.body.range_in(source).is_some())
        {
            return None;
        }
        Some(function)
    }

    fn span_owner(&self, start: usize, end: usize) -> Option<&SpanOwner<'a>> {
        if start >= end {
            return None;
        }
        let after = self
            .by_byte_start
            .partition_point(|owner| owner.range.start <= start);
        (0..after)
            .rev()
            .take_while(|&i| self.byte_reach[i] >= end)
            .map(|i| &self.by_byte_start[i])
            .find(|owner| end <= owner.range.end)
    }

    /// Resolve a seam's retained byte anchor through the same evidence and
    /// ambiguity authority used by shape construction. Geometry-free synthetic
    /// profiles may supply a line only when no measured function owns the
    /// anchor; even then exactly one production definition must own the line.
    pub(crate) fn production_owner_at(
        &self,
        offset: usize,
        synthetic_line: Option<usize>,
    ) -> Option<&'a FunctionSummary> {
        if let Some(owner) = self.span_owner(offset, offset.checked_add(1)?) {
            let line = owner.function.start_line;
            let after = self
                .unplaced_evidence
                .partition_point(|range| *range.start() <= owner.function.end_line);
            if after > 0 && *self.unplaced_evidence[after - 1].end() >= line {
                return None;
            }
            return (!owner.evidence && !owner.ambiguous).then_some(owner.function);
        }
        let line = synthetic_line?;
        let after = self
            .by_start
            .partition_point(|function| function.start_line <= line);
        let mut candidates = (0..after)
            .rev()
            .take_while(|&i| self.reach[i] >= line)
            .map(|i| self.by_start[i])
            .filter(|function| line <= function.end_line);
        let function = candidates.next()?;
        (candidates.next().is_none() && !function.source_role.is_evidence_role())
            .then_some(function)
    }

    #[cfg(test)]
    pub(crate) fn owner(&self, line: usize) -> Option<&'a FunctionSummary> {
        let after = self
            .by_start
            .partition_point(|function| function.start_line <= line);
        (0..after)
            .rev()
            .take_while(|&i| self.reach[i] >= line)
            .map(|i| self.by_start[i])
            .find(|function| line <= function.end_line)
    }

    /// Whether `owner` is the only indexed function that starts or ends on
    /// a line of `first..=last` (#14139). Ownership is resolved by line, so
    /// when another function begins or ends on one of those lines (two
    /// functions written on one line, say) the line cannot say which of them
    /// holds the shape, and a per-owner decision must not be attached.
    /// A function that merely encloses the whole span (an outer function
    /// around a nested one) does not make the owner ambiguous.
    pub(crate) fn owns_lines_alone(
        &self,
        owner: &FunctionSummary,
        first: usize,
        last: usize,
    ) -> bool {
        let after = self
            .by_start
            .partition_point(|function| function.start_line <= last);
        let bounded = |line: usize| first <= line && line <= last;
        !(0..after)
            .rev()
            .take_while(|&i| self.reach[i] >= first)
            .map(|i| self.by_start[i])
            .filter(|function| !std::ptr::eq(*function, owner))
            .any(|function| bounded(function.start_line) || bounded(function.end_line))
    }
}

/// Every indexed function whose line span contains `line`, outermost and
/// nested alike. `find_owner_function` names only the innermost one; review
/// placement needs the whole chain to know whether a seam owner's span
/// overlaps a changed line that owner attribution bound to a nested function.
pub(crate) fn find_enclosing_functions<'a>(
    index: &'a RustIndex,
    file: &Path,
    line: usize,
) -> impl Iterator<Item = &'a FunctionSummary> {
    find_file_facts(index, file)
        .into_iter()
        .flat_map(|facts| facts.functions.iter())
        .filter(move |f| f.start_line <= line && line <= f.end_line)
}

pub(crate) fn find_file_facts<'a>(index: &'a RustIndex, file: &Path) -> Option<FileFactsView<'a>> {
    if let Some(summary) = index.files().get(file) {
        return Some(summary);
    }
    // Repo seams normalize their file identity to `/` separators
    // (#3469 family) while index keys keep the producing host's
    // separators. On the opposite-separator host the component-wise
    // lookup above misses (`src\pricing.rs` is a single component on
    // Linux), so fall back to matching normalized key forms. The scan
    // only runs after the direct lookup missed, so native-separator
    // inputs keep the exact-lookup cost. Non-UTF-8 paths fail closed:
    // lossy replacement characters can collapse distinct names into
    // one form and attribute the wrong owner, so neither side of the
    // comparison may pass through lossy conversion.
    let target = file.to_str()?.replace('\\', "/");
    index.files().iter().find_map(|(key, summary)| {
        let key_text = key.to_str()?;
        (key_text.replace('\\', "/") == target).then_some(summary)
    })
}

/// `/`-separated display form of a path, independent of the host's
/// native separator. Used by [`is_test_file`] to judge the normalized
/// form; lossy text is safe here because replacement characters can
/// never become separators. The [`find_owner_function`] fallback does
/// NOT use this helper — identity attribution must not pass through
/// lossy conversion.
fn normalize_display(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

pub fn changed_nodes_for_lines(
    index: &RustIndex,
    file: &Path,
    lines: &[usize],
) -> Vec<SyntaxNodeFact> {
    let Some(facts) = index.files().get(file) else {
        return Vec::new();
    };
    let ranges = lines
        .iter()
        .map(|line| TextRange {
            start_line: *line,
            start_column: 1,
            end_line: *line,
            end_column: usize::MAX,
        })
        .collect::<Vec<_>>();
    RaRustSyntaxAdapter.changed_nodes(facts.functions, &ranges)
}

pub(crate) fn is_test_file(path: &Path) -> bool {
    let normalized = normalize_display(path);
    normalized == "tests" || normalized.starts_with("tests/") || normalized.contains("/tests/")
}

/// Unindexed paths whose name alone says they may hold Rust tests (#5316).
/// An inline `#[cfg(test)]` module in an ordinary source file is not named
/// here; [`unindexed_file_may_hold_rust_tests`] reads the content for it.
pub(crate) fn path_may_hold_unindexed_rust_tests(path: &Path) -> bool {
    if is_test_file(path) {
        return true;
    }
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            name == "tests.rs"
                || name.ends_with("_tests.rs")
                || name.ends_with("_test.rs")
                || (name.starts_with("test_") && name.ends_with(".rs"))
                || name == "integration_tests.rs"
        })
}

/// #5316: whether an unindexed Rust file may hold tests, by name first and
/// then by content. A file that cannot be read fails closed as "may hold".
pub(crate) fn unindexed_file_may_hold_rust_tests(root: &Path, path: &Path) -> bool {
    path_may_hold_unindexed_rust_tests(path)
        || std::fs::read_to_string(root.join(path))
            .map_or(true, |source| source_may_hold_rust_tests(&source))
}

/// #5316: source text with an attribute that names a test, such as
/// `#[cfg(test)]`, `#[cfg(all(test, unix))]`, `#[test]`, `#[tokio::test]`,
/// `#[test_case(..)]`, `#[rstest]` or `#![cfg(test)]`. Over-matching only
/// widens the abstention to `static_unknown`; it never adds reach.
pub(crate) fn source_may_hold_rust_tests(source: &str) -> bool {
    source.lines().any(|line| {
        let line = line.trim_start();
        let Some(attribute) = line.strip_prefix("#[").or_else(|| line.strip_prefix("#![")) else {
            return false;
        };
        mentions_rust_test_marker(attribute)
    })
}

/// Conservative token check. A mention may withhold first-test guidance,
/// but never establishes a runnable test or credits a test with reach.
pub(crate) fn mentions_rust_test_marker(text: &str) -> bool {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .any(|token| {
            token == "test"
                || token.starts_with("test_")
                || token == "rstest"
                || token == "quickcheck"
        })
}

#[cfg(test)]
mod tests;

#[cfg(all(test, feature = "lang-rust"))]
mod shape_owner_tests;
