use super::*;
use crate::analysis::syntax::{parse_clean_source_file, unraw_identifier};
use crate::analysis::test_grip_evidence::owner_result_binding::ParsedTestFile;
use crate::analysis::test_grip_evidence::shared_grips::SharedGrips;
use crate::analysis::value_resolution::{FileValueScan, ValueEnvFacts};
use crate::domain::StaticLimitKind;
use rayon::prelude::*;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

// Original TestFact arena address: process-local only, never serialized.
type InlineErrorHelperKey = (usize, usize, String);
type InlineErrorHelperOwners = BTreeSet<String>;

type OtherFunctionPinKey = (usize, usize, usize, Option<SeamKind>);

/// Precomputed per-test facts for repo seam evidence consumers. This
/// avoids repeatedly tokenizing the same test assertions and import
/// lines while classifying every seam in a workspace.
pub(crate) struct CompactGripContext<'a> {
    pub(in crate::analysis::test_grip_evidence) index: &'a RustIndex,
    boundary_chains: Mutex<BTreeMap<String, Option<crate::analysis::classify::HelperChain>>>,
    pub(in crate::analysis::test_grip_evidence) property_macros:
        crate::analysis::language::PropertyMacroMentionIndex<'a>,
    pub(in crate::analysis::test_grip_evidence) tests: Vec<CompactTest<'a>>,
    // Assertion-local helper custody through authenticated free-owner calls.
    // A discarded helper elsewhere in the same test supplies no custody here.
    inline_error_helper_owners: BTreeMap<InlineErrorHelperKey, InlineErrorHelperOwners>,
    pub(in crate::analysis::test_grip_evidence) tests_by_call_name: BTreeMap<String, Vec<usize>>,
    /// Tests whose call is spelled through a direct import alias of a
    /// production function: imported name -> the test, the import's module
    /// path (slash-separated), whether that path is `crate::`-relative, the
    /// alias spelling and the call line. A relative path resolves against
    /// the test's own crate; a package-qualified one names the owner's
    /// package (#14508).
    pub(in crate::analysis::test_grip_evidence) tests_by_direct_owner_alias:
        BTreeMap<String, Vec<DirectOwnerAliasEntry>>,
    /// Per test file: start lines of every indexed non-test function, keyed by
    /// name, so the alias shadow guard can tell a same-module declaration
    /// from a sibling module's (#14508 review).
    local_function_starts_by_file: BTreeMap<PathBuf, BTreeMap<String, Vec<usize>>>,
    pub(in crate::analysis::test_grip_evidence) tests_by_helper_owner_call_name:
        BTreeMap<String, Vec<usize>>,
    /// Tests whose helper chain reaches the owner name through a
    /// free-function call spelling; a free owner matches only here
    /// (#6713 review).
    pub(in crate::analysis::test_grip_evidence) tests_by_free_helper_owner_call_name:
        BTreeMap<String, Vec<usize>>,
    pub(in crate::analysis::test_grip_evidence) tests_by_target_affinity_owner_call_name:
        BTreeMap<String, Vec<usize>>,
    /// The free-spelling projection of the target-affinity index (#6713
    /// review).
    pub(in crate::analysis::test_grip_evidence) tests_by_free_target_affinity_owner_call_name:
        BTreeMap<String, Vec<usize>>,
    pub(in crate::analysis::test_grip_evidence) tests_by_assertion_token:
        BTreeMap<String, Vec<usize>>,
    pub(in crate::analysis::test_grip_evidence) tests_by_file_stem: BTreeMap<String, Vec<usize>>,
    /// Tests in crate-root files (`lib.rs`, `main.rs`), keyed by the
    /// separator-normalized path. A crate root has no module stem, so its
    /// inline tests relate only to an owner in that exact file (#5395).
    pub(in crate::analysis::test_grip_evidence) tests_by_crate_root_file:
        BTreeMap<String, Vec<usize>>,
    pub(in crate::analysis::test_grip_evidence) tests_by_import_token: BTreeMap<String, Vec<usize>>,
    /// Indexed-function counts by exact name, built once per context (#5201).
    /// Per-seam `OwnerContext` resolution reads this instead of scanning
    /// `index.functions` per seam.
    function_name_counts: BTreeMap<String, usize>,
    name_module_candidates: NameModuleCandidateIndex,
    inherent_helper_reach: Mutex<BTreeMap<(usize, String), bool>>,
    /// Source answers the helper walk shares across tests and owners for the
    /// whole run; see [`HelperWalkMemo`].
    helper_walk: HelperWalkMemo,
    owner_named_cache: Mutex<BTreeMap<String, Vec<usize>>>,
    same_module_cache: Mutex<BTreeMap<String, Vec<usize>>>,
    pub(in crate::analysis::test_grip_evidence) source_digest_cache:
        Mutex<BTreeMap<&'a Path, String>>,
    /// Per test file: evidence-role function indices grouped by start line,
    /// built on first use. See [`Self::unique_evidence_function`].
    evidence_functions_by_line_cache: Mutex<BTreeMap<&'a Path, BTreeMap<usize, Vec<usize>>>>,
    /// Run-scoped parser reuse for owner-result binding inspection: the
    /// parse, its line index, and its test-function lookup, built once per
    /// file instead of once per seam and related test.
    parsed_sources: Mutex<BTreeMap<&'a Path, Option<Arc<ParsedTestFile>>>>,
    /// Cache an oracle refusal per index-resident owner, test and assertion.
    /// A direct call requires the stronger closed-constant proof. Other
    /// relations can refuse an assertion with the ordinary other-function test.
    /// Both decisions depend only on the index and survive window boundaries.
    other_function_pin_decisions: Mutex<std::collections::HashMap<OtherFunctionPinKey, bool>>,
    /// Manifest-backed default target identity, once per observer file.
    /// Small, immutable-index answers survive evidence window boundaries.
    default_unit_test_files: Mutex<BTreeMap<&'a Path, bool>>,
    pub(super) private_visibility: super::visibility::PrivateVisibilityMemo,
    /// Per production file: the parser-backed module layout new-test-target
    /// admission reads. File-bounded and small, so it survives windows.
    pub(in crate::analysis::test_grip_evidence) inline_unit_layouts:
        crate::analysis::new_test_target::InlineUnitLayoutMemo,
    /// Per seam file: functions sorted for owner lookup. Every seam resolves
    /// its owner several times, and the plain lookup scans the whole file's
    /// function list each time, so a 200k-function file spent 27% of cold
    /// pilot there. File-bounded, so it survives windows.
    owner_lookups: Mutex<BTreeMap<PathBuf, Option<Arc<rust_index::FileOwnerLookup<'a>>>>>,
    /// Per owner file: fixture-shaped function names. The set depends only
    /// on the file, but every seam re-filtered its file's whole function
    /// list and searched each body for `#[fixture]`.
    fixture_names: Mutex<BTreeMap<&'a Path, Arc<BTreeSet<String>>>>,
    /// Bounded transitive-reach facts (RIPR-SPEC-0114/0118), shared with
    /// `ripr check`. The call graph builds on first use, so a run whose
    /// seams all have related tests never pays for it.
    pub(in crate::analysis::test_grip_evidence) transitive_reach:
        crate::analysis::classify::TransitiveReachIndex<'a>,
    /// Built on first use; see [`Self::type_mentions`].
    type_mentions: OnceLock<crate::analysis::test_grip_evidence::reach_limit::TypeMentionIndex>,
    /// Per owner id: the unresolved-reach summary, or `None` when the
    /// `no` reach is established. Seams share owners.
    unresolved_reach: Mutex<BTreeMap<String, Option<(String, StaticLimitKind)>>>,
    /// Built on first use; see [`Self::unseen_reach_names`].
    unseen_reach_names: OnceLock<crate::analysis::classify::UnseenReachNames>,
    /// One shared record per distinct related-test grip (#5341, #5362).
    /// Seams relate to the same tests over and over: on ripr-swarm 10,000
    /// seams hold 1.28M related-test entries but only about 15k distinct
    /// records; sharing them cut the cold-pilot peak from 1.42 GB to about 700 MB.
    /// Records are immutable, so sharing one does not couple seams. Window
    /// boundaries drop only the records no seam holds any more.
    shared_grips: Mutex<SharedGrips>,
    /// Run-scoped owner-pin syntax shared by every seam this context
    /// serves (#8282). A fresh instance per seam re-paid the lazily
    /// computed whole-index facts — the trusted-macro ambiguity pass,
    /// target roots, resolved module declarations — once per seam, so a
    /// repo walk re-paid the first full-index pass O(seams) times and a
    /// ripr-swarm-sized scan never converged. Every cache inside is keyed
    /// by the immutable index this context borrows, so one seam's
    /// answers cannot alias another's. Its memos are `SyncMemo`s, so the
    /// rayon workers of `EvidencePass` read it directly; an outer lock
    /// would hold every worker behind one syntax query (the first scan
    /// ran in line while holding it). Not window-cleared: nothing in
    /// here derives from bytes a window can change, only from the index.
    pin_syntax: crate::analysis::classify::OwnerPinSyntax,
    /// When set, test-target authority reuses one filesystem capture per pass
    /// (#4292).
    pass_filesystem_currentness:
        Option<Arc<crate::analysis::facts::EvidencePassFilesystemCurrentness>>,
}

/// Tests whose per-test facts one context-build step computes before it
/// checks for cancellation again. On ripr-swarm a test costs about 160 µs on
/// one thread, so a chunk is tens of milliseconds of work.
const CONTEXT_TEST_CHUNK: usize = 512;

/// One test's context facts, derived from the index and the context's
/// whole-index tables alone, so tests can compute them on any thread.
struct ContextTestFacts {
    inline_error_helper_owners: BTreeMap<InlineErrorHelperKey, InlineErrorHelperOwners>,
    import_tokens: BTreeSet<String>,
    file_key: ContextTestFileKey,
    path_normalized: String,
    module_path: Option<String>,
    name_lower: String,
    call_names: BTreeSet<String>,
    assertion_tokens: BTreeSet<String>,
    helper_owner_call_names: BTreeSet<String>,
    free_spelling_helper_owner_call_names: BTreeSet<String>,
    target_affinity_owner_call_names: BTreeSet<String>,
    free_spelling_target_affinity_owner_call_names: BTreeSet<String>,
    ambiguous_target_affinity_owner_call_names: BTreeSet<String>,
    code_lines: Vec<String>,
}

/// Which file posting map a test joins: its module stem, else its
/// crate-root file (#5395), else neither.
enum ContextTestFileKey {
    Stem(String),
    CrateRoot(String),
    None,
}

#[cfg(test)]
thread_local! {
    /// What the last context build on this thread decided for its per-test
    /// facts: `Some(true)` when it mapped them over the rayon pool,
    /// `Some(false)` when it computed them in line.
    static LAST_CONTEXT_TESTS_FAN_OUT: std::cell::Cell<Option<bool>> =
        const { std::cell::Cell::new(None) };
}

/// Whether the context's per-test facts map over the rayon pool. A context
/// built on a pool worker stays in line under the same guard as the
/// owner-pin scans (#8756): a worker blocked in a nested `par_iter` can steal
/// sibling work that needs a memo lock its own stack holds.
fn context_tests_fan_out() -> bool {
    let fan_out = crate::analysis::classify::nested_parallelism_allowed();
    #[cfg(test)]
    LAST_CONTEXT_TESTS_FAN_OUT.with(|last| last.set(Some(fan_out)));
    fan_out
}

/// Maps `read` over `items` in order, on the rayon pool when `fan_out`. For
/// the context's index-wide tables: each read is a pure function of one file
/// or function, so the collected order, and every table folded from it, is
/// that of the in-line walk (#13738). `fan_out` is decided once by the
/// context build, off the pool, because its tables are built inside
/// `rayon::join`, whose branches already run on a worker.
fn read_in_order<T: Sync, R: Send>(
    items: &[T],
    fan_out: bool,
    read: impl Fn(&T) -> R + Sync + Send,
) -> Vec<R> {
    if fan_out {
        items.par_iter().map(read).collect()
    } else {
        items.iter().map(read).collect()
    }
}

/// The non-empty `read` of every indexed file, keyed by its path.
fn read_files<R: Send>(
    index: &RustIndex,
    fan_out: bool,
    read: impl Fn(&str) -> BTreeMap<String, R> + Sync + Send,
) -> BTreeMap<PathBuf, BTreeMap<String, R>> {
    let files: Vec<_> = index
        .files()
        .iter()
        .map(|(file, facts)| (file, facts.data().source.as_ref()))
        .collect();
    let read = read_in_order(&files, fan_out, |(_, source): &(&PathBuf, &str)| {
        read(source)
    });
    files
        .into_iter()
        .zip(read)
        .filter(|(_, found)| !found.is_empty())
        .map(|((file, _), found)| (file.clone(), found))
        .collect()
}

/// One alias-spelled call of a directly imported owner (#14508).
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::analysis::test_grip_evidence) struct DirectOwnerAliasEntry {
    pub(in crate::analysis::test_grip_evidence) test_index: usize,
    /// Slash-separated module segments of the import.
    pub(in crate::analysis::test_grip_evidence) module_path: String,
    /// The import was written `crate::`-relative.
    pub(in crate::analysis::test_grip_evidence) crate_relative: bool,
    pub(in crate::analysis::test_grip_evidence) alias: String,
    pub(in crate::analysis::test_grip_evidence) call_line: usize,
    /// Number of enclosing `mod` scopes at the import, so the local-function
    /// shadow guard can tell an enclosing declaration from a nearer one
    /// (#14508 review).
    pub(in crate::analysis::test_grip_evidence) module_depth: usize,
}

/// Candidate generation only: the existing `contains` and `same_module`
/// predicates remain the authority for admitting relations.
#[derive(Default)]
struct NameModuleCandidateIndex {
    name_trigrams: BTreeMap<[u8; 3], Vec<usize>>,
    module_prefixes: BTreeMap<String, Vec<usize>>,
}

impl NameModuleCandidateIndex {
    fn insert(&mut self, index: usize, name: &str, module: Option<&str>) {
        let trigrams = name
            .as_bytes()
            .windows(3)
            .map(|window| [window[0], window[1], window[2]]);
        for trigram in trigrams.collect::<BTreeSet<_>>() {
            self.name_trigrams.entry(trigram).or_default().push(index);
        }
        if let Some(module) = module {
            // Include the exact module and all slash-delimited ancestors.
            // An owner parent may also match an underscore-flattened prefix.
            self.module_prefixes
                .entry(module.to_string())
                .or_default()
                .push(index);
            for (position, _) in module.match_indices('/') {
                self.module_prefixes
                    .entry(module[..position].to_string())
                    .or_default()
                    .push(index);
            }
        }
    }

    fn name_candidates(&self, query: &str, test_count: usize) -> Vec<usize> {
        if query.len() < 3 {
            // Sub-byte-trigram names have no safe indexed key.
            return (0..test_count).collect();
        }
        let mut rarest: Option<&Vec<usize>> = None;
        for window in query.as_bytes().windows(3) {
            let Some(indices) = self.name_trigrams.get(&[window[0], window[1], window[2]]) else {
                return Vec::new();
            };
            if rarest.is_none_or(|prior| indices.len() < prior.len()) {
                rarest = Some(indices);
            }
        }
        rarest.cloned().unwrap_or_default()
    }

    fn module_candidates(&self, owner_module: &str) -> Vec<usize> {
        let Some((parent, _)) = owner_module.rsplit_once('/') else {
            return Vec::new();
        };
        if parent.is_empty() {
            return Vec::new();
        }
        let mut indices = self
            .module_prefixes
            .get(parent)
            .cloned()
            .unwrap_or_default();
        let flattened = parent.replace('/', "_");
        if flattened != parent {
            indices.extend(
                self.module_prefixes
                    .get(&flattened)
                    .into_iter()
                    .flatten()
                    .copied(),
            );
        }
        indices.sort_unstable();
        indices.dedup();
        indices
    }
}

pub(in crate::analysis::test_grip_evidence) struct CompactTest<'a> {
    pub(in crate::analysis::test_grip_evidence) test: &'a TestSummary,
    pub(in crate::analysis::test_grip_evidence) path_normalized: String,
    pub(in crate::analysis::test_grip_evidence) module_path: Option<String>,
    pub(in crate::analysis::test_grip_evidence) name_lower: String,
    pub(in crate::analysis::test_grip_evidence) call_names: BTreeSet<String>,
    pub(in crate::analysis::test_grip_evidence) assertion_tokens: BTreeSet<String>,
    pub(in crate::analysis::test_grip_evidence) helper_owner_call_names: BTreeSet<String>,
    /// The subset of `helper_owner_call_names` whose helper-body call
    /// spells a bare or module-qualified free-function call; a free owner
    /// is credited only through these (#6713 review).
    pub(in crate::analysis::test_grip_evidence) free_spelling_helper_owner_call_names:
        BTreeSet<String>,
    pub(in crate::analysis::test_grip_evidence) target_affinity_owner_call_names: BTreeSet<String>,
    /// The free-spelling projection of `target_affinity_owner_call_names`
    /// (#6713 review).
    pub(in crate::analysis::test_grip_evidence) free_spelling_target_affinity_owner_call_names:
        BTreeSet<String>,
    pub(in crate::analysis::test_grip_evidence) ambiguous_target_affinity_owner_call_names:
        BTreeSet<String>,
    /// Only stripped lines relevant to import-affinity and owner-import readers.
    /// All other body facts remain in the borrowed test summary.
    pub(in crate::analysis::test_grip_evidence) code_lines: Vec<String>,
    /// Per-test facts; build through [`CompactTest::value_facts`] so the
    /// whole-file part comes from `file_value_scan`, never a fresh scan.
    value_facts: OnceLock<ValueEnvFacts>,
    /// Shared by every test in the same file.
    pub(in crate::analysis::test_grip_evidence) file_value_scan: Arc<OnceLock<FileValueScan>>,
}

impl CompactTest<'_> {
    /// Per-test value-resolution facts, built on first use. The whole-file
    /// part is built once per file and shared across that file's tests.
    pub(in crate::analysis::test_grip_evidence) fn value_facts(
        &self,
        index: &RustIndex,
    ) -> &ValueEnvFacts {
        self.value_facts.get_or_init(|| {
            let file_scan = self
                .file_value_scan
                .get_or_init(|| FileValueScan::build(self.test, index));
            ValueEnvFacts::build(self.test, file_scan, index)
        })
    }
}

/// Lock a memo. Every memo holds keyed, deterministic results, so a panic
/// on another worker cannot leave a wrong entry behind; recover the map.
pub(in crate::analysis::test_grip_evidence) fn memo<T>(memo: &Mutex<T>) -> MutexGuard<'_, T> {
    memo.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Opt-in phase timing keeps large-workspace context preparation attributable.
fn context_build_phase<T>(name: &str, work: impl FnOnce() -> T) -> T {
    let started = Instant::now();
    trace_latency_phase("evidence_context_build", name, Duration::ZERO);
    let result = work();
    trace_latency_phase("evidence_context_built", name, started.elapsed());
    result
}

fn count_functions_by_name(index: &RustIndex) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for function in index.functions().iter() {
        *counts
            .entry(unraw_identifier(&function.name).to_owned())
            .or_default() += 1;
    }
    counts
}

impl<'a> CompactGripContext<'a> {
    pub(in crate::analysis::test_grip_evidence) fn inline_error_helper_reaches_owner(
        &self,
        test: &TestSummary,
        oracle: &OracleFact,
        owner: &FunctionSummary,
    ) -> bool {
        self.inline_error_helper_owners
            .get(&(
                std::ptr::from_ref(test).addr(),
                oracle.line,
                oracle.text.clone(),
            ))
            .is_some_and(|names| names.contains(&owner.name))
    }

    pub(crate) fn clear_window_memos(&self) {
        memo(&self.owner_named_cache).clear();
        memo(&self.same_module_cache).clear();
        memo(&self.parsed_sources).clear();
        memo(&self.inherent_helper_reach).clear();
        self.helper_walk.clear_owner_answers();
        self.transitive_reach.clear_reaching_memo();
        memo(&self.shared_grips).release_unheld();
    }

    /// The run's shared copy of `grip`: an equal record already handed out,
    /// or `grip` itself, now shared.
    pub(in crate::analysis::test_grip_evidence) fn share_grip(
        &self,
        grip: RelatedTestGrip,
    ) -> Arc<RelatedTestGrip> {
        memo(&self.shared_grips).share(grip)
    }

    /// The run-scoped owner-pin syntax every seam of this context shares
    /// (#8282).
    pub(in crate::analysis::test_grip_evidence) fn pin_syntax(
        &self,
    ) -> &crate::analysis::classify::OwnerPinSyntax {
        &self.pin_syntax
    }

    /// Whether `test` reaches `owner_name` through the alias spelling
    /// `call.name` at `call.line` (#14508). The table lookup is
    /// allocation-free; on a lexical-fallback file the binding check masks
    /// the body per alias call, so this is not a constant-time query there.
    ///
    /// The table stores one row per resolved call line, so the row's own
    /// identity is the authority: the row must name this exact call line and
    /// its import module must name the owner's module. A nested
    /// `use rival::different_function as dt` binds a later `dt(..)` to another
    /// function, and a same-named import of another module must not borrow an
    /// outer owner row's credit (#14508 review).
    pub(in crate::analysis::test_grip_evidence) fn is_direct_owner_alias(
        &self,
        test: &CompactTest<'_>,
        owner_name: &str,
        owner_file: &Path,
        call: &CallFact,
    ) -> bool {
        let Some(entries) = self.tests_by_direct_owner_alias.get(owner_name) else {
            return false;
        };
        // An imported alias is a local name, so only a bare `alias(..)`
        // spelling binds to it. A same-line `rival::alias(..)` names that
        // module's function and must not borrow the row (#14508 review).
        if !crate::analysis::classify::call_text_spells_bare_free_call(&call.text, &call.name) {
            return false;
        }
        // The shadow guards are expensive and only decide a call that is
        // already spelled like one of this owner's aliases at this line, so
        // find the matching entry first and run them once for that call
        // (#14508 review).
        let Some(matched) = entries.iter().find(|entry| {
            entry.alias == call.name
                && entry.call_line == call.line
                && self
                    .tests
                    .get(entry.test_index)
                    .is_some_and(|indexed| std::ptr::eq(indexed.test, test.test))
        }) else {
            return false;
        };
        if self.alias_binding_shadows_call(test, &call.name, call.line)
            || self.local_function_shadows_call(test, &call.name, matched.module_depth)
        {
            return false;
        }
        let file_stem = module_stem(owner_file).unwrap_or_default();
        let owner_crate_root = if file_stem.is_empty() {
            crate_root_file_key(owner_file)
        } else {
            None
        };
        let owner_is_crate_root = owner_crate_root.is_some();
        let owner_prefix = super::package_prefix(owner_file);
        entries.iter().any(|entry| {
            entry.alias == call.name
                && entry.call_line == call.line
                && self
                    .tests
                    .get(entry.test_index)
                    .is_some_and(|indexed| std::ptr::eq(indexed.test, test.test))
                && !self.local_module_shadows_alias(test, &entry.module_path, owner_name)
                && super::direct_owner_alias_module_matches(
                    &entry.module_path,
                    entry.crate_relative,
                    owner_is_crate_root,
                    owner_crate_root.as_deref(),
                    test.test.file.as_path(),
                    Some(owner_file),
                    owner_prefix.as_deref(),
                    self.index,
                )
        })
    }

    /// Whether a `let`, nested `fn` name, closure parameter, `for`/match-arm/
    /// `if let`/`while let` pattern, or nested-fn parameter named `call_name`
    /// encloses the call at `call_line`, so the alias-spelled call binds to
    /// that local value rather than to the imported owner (#14508 review). A
    /// `let` keeps the end-of-function over-approximation; the other forms are
    /// bounded by their body or arm.
    pub(in crate::analysis::test_grip_evidence) fn alias_binding_shadows_call(
        &self,
        test: &CompactTest<'_>,
        call_name: &str,
        call_line: usize,
    ) -> bool {
        // A `const`, `static` or tuple `struct` item is visible throughout its
        // block, so one anywhere in the test body may be what the call reads
        // (#14508 review).
        if body_declares_value_item(&test.test.body, call_name) {
            return true;
        }
        let body_line = call_line.saturating_sub(test.test.start_line);
        // The parser builds no pattern or item inside a macro input, and the
        // line-based import scopes read neither a glob nor the order of an
        // import and a call on one line. Each may rebind the name.
        let masked = crate::analysis::extract::mask_comments_and_strings(&test.test.body);
        if crate::analysis::syntax::renamed_import::macro_inputs_may_bind(&masked, call_name)
            || body_import_may_rebind(&masked, body_line, call_name)
        {
            return true;
        }
        let lexical = self
            .index
            .files()
            .get(&test.test.file)
            .is_some_and(|facts| facts.used_lexical_fallback);
        if lexical {
            crate::analysis::extract::ShadowAuthority::LexicalMaskedBody
                .body_may_shadow_callee_on_line(&masked, call_name, body_line)
        } else {
            crate::analysis::extract::ShadowAuthority::ParserBodyFacts {
                nested_fn_names: &test.test.nested_fn_names,
                let_bindings: &test.test.let_bindings,
            }
            .body_may_shadow_callee_on_line("", call_name, body_line)
                || crate::analysis::syntax::scoped_binding::scoped_binding_covers_line(
                    &test.test.body,
                    call_name,
                    body_line,
                )
        }
    }

    /// Whether `test`'s own module or a nearer module than the import
    /// declares a non-test function named `call_name`, so an alias-spelled
    /// call in that scope binds to the local function rather than to the
    /// directly imported owner (#14508 review). A declaration in an enclosing
    /// module than the import is shadowed by the import, and a sibling inline
    /// module's same-named function is a different name scope.
    ///
    /// Defence in depth today (#14570): no valid Rust shape is withheld by
    /// this answer alone. A declaration in the import's own module is E0255,
    /// and a declaration in a nested module is already withheld by the
    /// import-scope filter, because the alias reader does not follow
    /// `use super::*` into that module. Forcing this to `false` changes no
    /// test outcome. It becomes the deciding check the day the alias reader
    /// follows glob imports: a local `fn dt` beside `use super::*` then has
    /// to stay withheld while the same module without it gains the credit.
    pub(in crate::analysis::test_grip_evidence) fn local_function_shadows_call(
        &self,
        test: &CompactTest<'_>,
        call_name: &str,
        use_module_depth: usize,
    ) -> bool {
        let Some(starts) = self.local_function_starts_by_file.get(&test.test.file) else {
            return false;
        };
        let Some(lines) = starts.get(call_name) else {
            return false;
        };
        let Some(facts) = self.index.files().get(&test.test.file) else {
            // Without the source the module scopes cannot be read; fall back
            // to the file-wide answer (fail closed toward withholding).
            return true;
        };
        let scopes = crate::analysis::classify::module_scopes(&facts.source);
        lines.iter().any(|line| {
            scopes.declaration_shadows_import(*line, use_module_depth, test.test.start_line)
        })
    }

    /// Whether the test file declares an inline module chain that matches the
    /// alias's module path and defines the imported name, so the `crate::`
    /// path names that local module rather than the owner file (#14508
    /// review). A binary target's inline `mod pricing { fn owner }` is a
    /// different compilation unit from the library's `src/pricing.rs`, and
    /// the import binds to the local module.
    pub(in crate::analysis::test_grip_evidence) fn local_module_shadows_alias(
        &self,
        test: &CompactTest<'_>,
        alias_module: &str,
        imported_name: &str,
    ) -> bool {
        let Some(starts) = self.local_function_starts_by_file.get(&test.test.file) else {
            return false;
        };
        let Some(lines) = starts.get(imported_name) else {
            return false;
        };
        let Some(facts) = self.index.files().get(&test.test.file) else {
            return false;
        };
        // The alias path is absolute from the crate root, so the local
        // module's absolute path is the test file's own module path plus the
        // inline chain.
        let file_module = super::test_file_module_path(self.index, &test.test.file);
        let mut wanted: Vec<&str> = file_module
            .split('/')
            .filter(|segment| !segment.is_empty())
            .collect();
        wanted.extend(
            alias_module
                .split('/')
                .filter(|segment| !segment.is_empty()),
        );
        if wanted.is_empty() {
            return false;
        }
        let scopes = crate::analysis::classify::module_scopes(&facts.source);
        lines.iter().any(|line| {
            scopes
                .module_chain_at(*line)
                .is_some_and(|chain| chain == wanted)
        })
    }

    /// Whether every call of `call_name` in `test` is bound to a direct-owner
    /// import alias of a *different* function, so a same-named local function
    /// is not the callee (#14508 review). A test that also spells a genuine
    /// local call of the name keeps the generic direct-call credit.
    pub(in crate::analysis::test_grip_evidence) fn alias_spelling_binds_other_owner(
        &self,
        test: &TestSummary,
        call_name: &str,
        owner_name: &str,
    ) -> bool {
        let mut alias_lines = BTreeSet::new();
        for (imported_name, entries) in &self.tests_by_direct_owner_alias {
            if imported_name == owner_name {
                continue;
            }
            for entry in entries {
                if entry.alias == call_name
                    && self
                        .tests
                        .get(entry.test_index)
                        .is_some_and(|indexed| std::ptr::eq(indexed.test, test))
                {
                    alias_lines.insert(entry.call_line);
                }
            }
        }
        if alias_lines.is_empty() {
            return false;
        }
        if crate::analysis::classify::call_sits_in_an_unsettled_macro(self.index, test, call_name) {
            return false;
        }
        let mut saw_call = false;
        for call in test.calls.iter().filter(|call| call.name == call_name) {
            saw_call = true;
            if !alias_lines.contains(&call.line) {
                return false;
            }
        }
        saw_call
    }

    /// Pay the whole-index macro-site scan once, before the seam workers
    /// start, so it fans out over the pool instead of running in line on
    /// the first worker that needs it while the others wait (#9211).
    pub(in crate::analysis::test_grip_evidence) fn prime_pin_syntax_scan(&self) {
        self.pin_syntax.prime_workspace_macro_scan(self.index);
    }

    /// #8282 test witness: full-index macro-site passes the shared
    /// seam-walk instance paid.
    #[cfg(test)]
    pub(in crate::analysis) fn workspace_scan_passes(&self) -> u32 {
        self.pin_syntax.workspace_scan_passes()
    }

    /// Number of indexed functions named `name`, with an optional `r#` prefix
    /// ignored on both sides (#7021); 0 for unknown or
    /// empty names. Precomputed once per context instead of scanning
    /// `index.functions` per seam (#5201).
    pub(super) fn function_name_count(&self, name: &str) -> usize {
        if name.is_empty() {
            0
        } else {
            self.function_name_counts
                .get(unraw_identifier(name))
                .copied()
                .unwrap_or(0)
        }
    }

    pub(crate) fn new(index: &'a RustIndex) -> Self {
        match Self::build(index, None, || Ok::<(), std::convert::Infallible>(())) {
            Ok(context) => context,
            Err(never) => match never {},
        }
    }

    #[cfg(test)]
    pub(crate) fn try_new(index: &'a RustIndex) -> Result<Self, String> {
        Self::build(index, None, crate::analysis::cancellation::checkpoint)
    }

    pub(crate) fn try_new_with_pass_filesystem(
        index: &'a RustIndex,
        pass_filesystem: Arc<crate::analysis::facts::EvidencePassFilesystemCurrentness>,
    ) -> Result<Self, String> {
        Self::build(
            index,
            Some(pass_filesystem),
            crate::analysis::cancellation::checkpoint,
        )
    }

    /// Joins a context built before the pass (seam inventory's shared field
    /// context) to the pass's filesystem capture (#4292).
    pub(in crate::analysis::test_grip_evidence) fn attach_pass_filesystem(
        &mut self,
        pass_filesystem: Arc<crate::analysis::facts::EvidencePassFilesystemCurrentness>,
    ) {
        self.pass_filesystem_currentness = Some(pass_filesystem);
    }

    pub(in crate::analysis::test_grip_evidence) fn pass_filesystem_currentness(
        &self,
    ) -> Option<&crate::analysis::facts::EvidencePassFilesystemCurrentness> {
        self.pass_filesystem_currentness.as_deref()
    }

    pub(in crate::analysis::test_grip_evidence) fn boundary_chain(
        &self,
        owner: &crate::analysis::rust_index::FunctionSummary,
    ) -> Option<crate::analysis::classify::HelperChain> {
        let mut cache = memo(&self.boundary_chains);
        cache
            .entry(owner.id.0.clone())
            .or_insert_with(|| {
                let chain =
                    crate::analysis::classify::resolve_repo_boundary_chain(&owner.name, self.index);
                (!chain.hops.is_empty()
                    && chain.hops.iter().all(|hop| {
                        crate::analysis::classify::function_declaration_is_async(
                            &hop.caller,
                            self.index,
                        ) == Some(false)
                    }))
                .then_some(chain)
            })
            .clone()
    }

    fn build<E>(
        index: &'a RustIndex,
        pass_filesystem_currentness: Option<
            Arc<crate::analysis::facts::EvidencePassFilesystemCurrentness>,
        >,
        mut checkpoint: impl FnMut() -> Result<(), E>,
    ) -> Result<Self, E> {
        checkpoint()?;
        let mut tests_by_call_name: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        let mut tests_by_direct_owner_alias: BTreeMap<String, Vec<DirectOwnerAliasEntry>> =
            BTreeMap::new();
        let mut tests_by_helper_owner_call_name: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        let mut tests_by_free_helper_owner_call_name: BTreeMap<String, Vec<usize>> =
            BTreeMap::new();
        let mut tests_by_target_affinity_owner_call_name: BTreeMap<String, Vec<usize>> =
            BTreeMap::new();
        let mut tests_by_free_target_affinity_owner_call_name: BTreeMap<String, Vec<usize>> =
            BTreeMap::new();
        let mut tests_by_assertion_token: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        let mut tests_by_file_stem: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        let mut tests_by_crate_root_file: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        let mut tests_by_import_token: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        let fan_out = context_tests_fan_out();
        let shared = context_build_phase("shared_index_tables", || {
            SharedIndexTables::build(index, fan_out)
        });
        checkpoint()?;
        let (same_file_helper_owner_call_pairs, helper_owner_call_pairs) =
            context_build_phase("helper_owner_calls_by_file", || {
                rayon::join(
                    || helper_owner_calls_by_file_with_fanout(index, &shared, true, fan_out),
                    || helper_owner_calls_by_file_with_fanout(index, &shared, false, fan_out),
                )
            });
        let (same_file_helper_owner_calls_by_file, same_file_free_helper_owner_calls_by_file) = (
            same_file_helper_owner_call_pairs.any_spelling,
            same_file_helper_owner_call_pairs.free_spelling,
        );
        let (helper_owner_calls_by_file, free_helper_owner_calls_by_file) = (
            helper_owner_call_pairs.any_spelling,
            helper_owner_call_pairs.free_spelling,
        );
        checkpoint()?;
        // The free variants are computed before the same-named locals bind,
        // so the builder functions stay callable (a local would shadow them).
        let unambiguous_free_test_helper_owner_calls_by_name =
            context_build_phase("unambiguous_free_test_helper_owner_calls_by_name", || {
                unambiguous_test_helper_owner_calls_by_name(&free_helper_owner_calls_by_file)
            });
        let unambiguous_test_helper_owner_calls_by_name =
            context_build_phase("unambiguous_test_helper_owner_calls_by_name", || {
                unambiguous_test_helper_owner_calls_by_name(&helper_owner_calls_by_file)
            });
        checkpoint()?;
        let free_helper_owner_calls_by_module_path =
            context_build_phase("free_helper_owner_calls_by_module_path", || {
                helper_owner_calls_by_module_path(index, &free_helper_owner_calls_by_file)
            });
        let helper_owner_calls_by_module_path =
            context_build_phase("helper_owner_calls_by_module_path", || {
                helper_owner_calls_by_module_path(index, &helper_owner_calls_by_file)
            });
        checkpoint()?;
        let direct_helper_import_aliases_by_file =
            context_build_phase("direct_helper_import_aliases_by_file", || {
                direct_helper_import_aliases_by_file(
                    index,
                    &helper_owner_calls_by_module_path,
                    fan_out,
                )
            });
        let direct_owner_import_aliases_by_file =
            context_build_phase("direct_owner_import_aliases_by_file", || {
                direct_owner_import_aliases_by_file(index, fan_out)
            });
        checkpoint()?;
        let production_helper_owner_calls_by_package =
            context_build_phase("production_helper_owner_calls_by_package", || {
                production_helper_owner_calls_by_package(&helper_owner_calls_by_file)
            });
        let free_production_helper_owner_calls_by_package =
            context_build_phase("free_production_helper_owner_calls_by_package", || {
                free_production_helper_owner_calls_by_package(
                    &helper_owner_calls_by_file,
                    &free_helper_owner_calls_by_file,
                )
            });
        checkpoint()?;
        let TargetAffinityOwnerCalls {
            by_package: target_affinity_production_owner_calls_by_package,
            ambiguous_by_package: ambiguous_target_affinity_owner_calls_by_package,
            by_module_path: target_affinity_production_owner_calls_by_module_path,
            free_by_package: free_target_affinity_production_owner_calls_by_package,
            free_by_module_path: free_target_affinity_production_owner_calls_by_module_path,
        } = context_build_phase("target_affinity_owner_calls", || {
            TargetAffinityOwnerCalls::build(index, &shared, fan_out)
        });
        checkpoint()?;
        let SharedIndexTables {
            function_names_by_file,
            local_function_starts_by_file,
            module_import_aliases_by_file,
            unambiguous_production_owner_names_by_package,
            ..
        } = shared;
        let test_scoped_function_names_by_file =
            context_build_phase("test_scoped_function_names_by_file", || {
                test_scoped_function_names_by_file(index)
            });
        checkpoint()?;
        let function_name_counts =
            context_build_phase("function_name_counts", || count_functions_by_name(index));
        checkpoint()?;
        let qualified_helper_modules =
            QualifiedHelperModules::new(&helper_owner_calls_by_module_path);
        let free_qualified_helper_modules =
            QualifiedHelperModules::new(&free_helper_owner_calls_by_module_path);
        let target_affinity_qualified_modules =
            QualifiedHelperModules::new(&target_affinity_production_owner_calls_by_module_path);
        let free_target_affinity_qualified_modules = QualifiedHelperModules::new(
            &free_target_affinity_production_owner_calls_by_module_path,
        );
        let helper_owner_lookup = HelperOwnerCallLookup {
            helpers: &helper_owner_calls_by_file,
            unique_helpers: &unambiguous_test_helper_owner_calls_by_name,
            qualified_helpers: &helper_owner_calls_by_module_path,
            qualified_helper_modules: &qualified_helper_modules,
            production_helpers: &production_helper_owner_calls_by_package,
            free_helpers: &free_helper_owner_calls_by_file,
            free_unique_helpers: &unambiguous_free_test_helper_owner_calls_by_name,
            free_qualified_helpers: &free_helper_owner_calls_by_module_path,
            free_qualified_helper_modules: &free_qualified_helper_modules,
            free_production_helpers: &free_production_helper_owner_calls_by_package,
            local_function_names_by_file: &function_names_by_file,
            direct_helper_import_aliases_by_file: &direct_helper_import_aliases_by_file,
        };
        let mut file_value_scans: BTreeMap<&Path, Arc<OnceLock<FileValueScan>>> = BTreeMap::new();
        // The per-test facts read only the index and the tables above, so
        // they are computed a chunk at a time, in parallel where nesting is
        // allowed; the posting maps and the per-file scans are then filled
        // in test order, so every map and vector matches a serial build.
        let mut inline_error_helper_owners = BTreeMap::new();
        let facts_of = |test: &'a TestSummary| -> ContextTestFacts {
            let test_scoped_function_names = test_scoped_function_names_by_file.get(&test.file);
            let production_owner_names = package_scope(&test.file)
                .and_then(|package| unambiguous_production_owner_names_by_package.get(&package));
            let call_names = test
                .calls
                .iter()
                .map(|call| call.name.clone())
                .collect::<BTreeSet<_>>();
            let mut assertion_tokens = BTreeSet::new();
            for assertion in &test.assertions {
                for token in extract_identifier_tokens(&assertion.text) {
                    assertion_tokens.insert(token);
                }
            }
            let local_function_names = function_names_by_file.get(&test.file);
            let code_lines = test
                .body
                .lines()
                .map(strip_comments_and_strings)
                // Filter after stripping: removing a quoted segment can
                // itself form a qualified path in the existing scanner.
                .filter(|line| is_import_relevant_line(line))
                .collect::<Vec<_>>();
            let module_import_aliases = module_import_aliases_by_file.get(&test.file);
            let mut helper_owner_call_names = helper_owner_call_names_for_test(
                test,
                &call_names,
                &helper_owner_lookup,
                module_import_aliases,
                test_scoped_function_names,
                production_owner_names,
            );
            helper_owner_call_names.extend(same_file_helper_owner_call_names_for_test(
                test,
                &call_names,
                &same_file_helper_owner_calls_by_file,
                test_scoped_function_names,
                production_owner_names,
            ));
            let mut free_spelling_helper_owner_call_names =
                free_spelling_helper_owner_call_names_for_test(
                    test,
                    &call_names,
                    &helper_owner_lookup,
                    module_import_aliases,
                    test_scoped_function_names,
                    production_owner_names,
                );
            free_spelling_helper_owner_call_names.extend(
                same_file_helper_owner_call_names_for_test(
                    test,
                    &call_names,
                    &same_file_free_helper_owner_calls_by_file,
                    test_scoped_function_names,
                    production_owner_names,
                ),
            );
            let mut inline_error_helper_owners = BTreeMap::new();
            let mut inline_error_projection = None;
            for oracle in &test.assertions {
                let Some((call, line_offset)) =
                    crate::analysis::extract::inline_unwrap_err_owner_call(&oracle.text)
                else {
                    continue;
                };
                // Preserve the real binding context once per original test.
                // The result-producing callee alone supplies helper custody.
                let projected = inline_error_projection.get_or_insert_with(|| test.clone());
                projected.calls = extract_call_facts(&call, oracle.line + line_offset).into();
                let names = projected
                    .calls
                    .iter()
                    .map(|call| call.name.clone())
                    .collect();
                let mut free = free_spelling_helper_owner_call_names_for_test(
                    projected,
                    &names,
                    &helper_owner_lookup,
                    module_import_aliases,
                    test_scoped_function_names,
                    production_owner_names,
                );
                free.extend(same_file_helper_owner_call_names_for_test(
                    projected,
                    &names,
                    &same_file_free_helper_owner_calls_by_file,
                    test_scoped_function_names,
                    production_owner_names,
                ));
                if !free.is_empty() {
                    inline_error_helper_owners.insert(
                        (
                            std::ptr::from_ref(test).addr(),
                            oracle.line,
                            oracle.text.clone(),
                        ),
                        free,
                    );
                }
            }
            let mut target_affinity_owner_call_names = helper_owner_call_names_from_qualified_calls(
                &test.calls,
                &target_affinity_qualified_modules,
                module_import_aliases,
            );
            target_affinity_owner_call_names.extend(
                helper_owner_call_names_from_production_helpers(
                    test,
                    &call_names,
                    &target_affinity_production_owner_calls_by_package,
                    local_function_names,
                ),
            );
            let free_spelling_target_affinity_owner_call_names =
                free_spelling_target_affinity_owner_call_names_for_test(
                    test,
                    &call_names,
                    &free_target_affinity_qualified_modules,
                    &free_target_affinity_production_owner_calls_by_package,
                    module_import_aliases,
                    local_function_names,
                );
            let ambiguous_target_affinity_owner_call_names =
                ambiguous_owner_call_names_from_production_helpers(
                    test,
                    &ambiguous_target_affinity_owner_calls_by_package,
                    local_function_names,
                );
            target_affinity_owner_call_names.extend(
                helper_owner_call_names_from_same_file_unit_production_helpers(
                    test,
                    &target_affinity_production_owner_calls_by_package,
                    local_function_names,
                    test_scoped_function_names,
                    production_owner_names,
                ),
            );
            let file_key = match crate::analysis::classify::module_stem(&test.file) {
                Some(stem) => ContextTestFileKey::Stem(stem),
                None => crate_root_file_key(&test.file)
                    .map_or(ContextTestFileKey::None, ContextTestFileKey::CrateRoot),
            };
            ContextTestFacts {
                inline_error_helper_owners,
                import_tokens: import_affinity_tokens(&code_lines),
                file_key,
                path_normalized: normalize_path(&test.file),
                module_path: module_path_for_index(index, &test.file),
                name_lower: test.name.to_ascii_lowercase(),
                call_names,
                assertion_tokens,
                helper_owner_call_names,
                free_spelling_helper_owner_call_names,
                target_affinity_owner_call_names,
                free_spelling_target_affinity_owner_call_names,
                ambiguous_target_affinity_owner_call_names,
                code_lines,
            }
        };
        let indexed_tests: Vec<&'a TestSummary> = index.tests().iter().collect();
        let mut tests: Vec<CompactTest<'a>> = Vec::with_capacity(indexed_tests.len());
        let tests_started = Instant::now();
        trace_latency_phase("evidence_context_tests", "start", Duration::ZERO);
        for chunk in indexed_tests.chunks(CONTEXT_TEST_CHUNK) {
            checkpoint()?;
            let chunk_facts: Vec<ContextTestFacts> = if fan_out {
                chunk.par_iter().map(|&test| facts_of(test)).collect()
            } else {
                chunk.iter().map(|&test| facts_of(test)).collect()
            };
            for (&test, facts) in chunk.iter().zip(chunk_facts) {
                checkpoint()?;
                let test_index = tests.len();
                if test_index.is_multiple_of(4096) {
                    trace_latency_phase(
                        "evidence_context_tests",
                        &format!("processed_{test_index}"),
                        tests_started.elapsed(),
                    );
                }
                let ContextTestFacts {
                    inline_error_helper_owners: inline_owners,
                    import_tokens,
                    file_key,
                    path_normalized,
                    module_path,
                    name_lower,
                    call_names,
                    assertion_tokens,
                    helper_owner_call_names,
                    free_spelling_helper_owner_call_names,
                    target_affinity_owner_call_names,
                    free_spelling_target_affinity_owner_call_names,
                    ambiguous_target_affinity_owner_call_names,
                    code_lines,
                } = facts;
                inline_error_helper_owners.extend(inline_owners);
                for call_name in &call_names {
                    tests_by_call_name
                        .entry(call_name.clone())
                        .or_default()
                        .push(test_index);
                }
                if let Some(owner_aliases) = direct_owner_import_aliases_by_file.get(&test.file) {
                    for call in &test.calls {
                        // The alias names a free function and only the bare
                        // `alias(..)` spelling binds to the import. A qualified
                        // `rival::dt(..)` names that module's function even
                        // when the module name is lowercase (#14508 review).
                        if !crate::analysis::classify::call_text_spells_bare_free_call(
                            &call.text, &call.name,
                        ) {
                            continue;
                        }
                        if let Some(binding) = owner_aliases
                            .get(&call.name)
                            .and_then(|alias| alias.binding_at(call.line))
                        {
                            tests_by_direct_owner_alias
                                .entry(binding.name.clone())
                                .or_default()
                                .push(DirectOwnerAliasEntry {
                                    test_index,
                                    module_path: binding.module_path.clone(),
                                    crate_relative: binding.crate_relative,
                                    alias: call.name.clone(),
                                    call_line: call.line,
                                    module_depth: binding.module_depth,
                                });
                        }
                    }
                }
                for owner_name in &helper_owner_call_names {
                    tests_by_helper_owner_call_name
                        .entry(owner_name.clone())
                        .or_default()
                        .push(test_index);
                }
                for owner_name in &free_spelling_helper_owner_call_names {
                    tests_by_free_helper_owner_call_name
                        .entry(owner_name.clone())
                        .or_default()
                        .push(test_index);
                }
                for owner_name in &target_affinity_owner_call_names {
                    tests_by_target_affinity_owner_call_name
                        .entry(owner_name.clone())
                        .or_default()
                        .push(test_index);
                }
                for owner_name in &free_spelling_target_affinity_owner_call_names {
                    tests_by_free_target_affinity_owner_call_name
                        .entry(owner_name.clone())
                        .or_default()
                        .push(test_index);
                }
                for token in &assertion_tokens {
                    tests_by_assertion_token
                        .entry(token.clone())
                        .or_default()
                        .push(test_index);
                }
                match file_key {
                    ContextTestFileKey::Stem(stem) => {
                        tests_by_file_stem.entry(stem).or_default().push(test_index);
                    }
                    ContextTestFileKey::CrateRoot(path) => {
                        tests_by_crate_root_file
                            .entry(path)
                            .or_default()
                            .push(test_index);
                    }
                    ContextTestFileKey::None => {}
                }
                for token in import_tokens {
                    tests_by_import_token
                        .entry(token)
                        .or_default()
                        .push(test_index);
                }
                tests.push(CompactTest {
                    test,
                    path_normalized,
                    module_path,
                    name_lower,
                    call_names,
                    assertion_tokens,
                    helper_owner_call_names,
                    free_spelling_helper_owner_call_names,
                    target_affinity_owner_call_names,
                    free_spelling_target_affinity_owner_call_names,
                    ambiguous_target_affinity_owner_call_names,
                    code_lines,
                    value_facts: OnceLock::new(),
                    file_value_scan: Arc::clone(
                        file_value_scans.entry(test.file.as_path()).or_default(),
                    ),
                });
            }
        }
        trace_latency_phase(
            "evidence_context_tests",
            "finished",
            tests_started.elapsed(),
        );
        let mut name_module_candidates = NameModuleCandidateIndex::default();
        for (test_index, test) in tests.iter().enumerate() {
            checkpoint()?;
            name_module_candidates.insert(
                test_index,
                &test.name_lower,
                test.module_path.as_deref(),
            );
        }
        checkpoint()?;
        Ok(Self {
            inline_error_helper_owners,
            index,
            boundary_chains: Mutex::new(BTreeMap::new()),
            property_macros: crate::analysis::language::PropertyMacroMentionIndex::for_index(index),
            tests,
            tests_by_call_name,
            tests_by_direct_owner_alias,
            local_function_starts_by_file,
            tests_by_helper_owner_call_name,
            tests_by_free_helper_owner_call_name,
            tests_by_target_affinity_owner_call_name,
            tests_by_free_target_affinity_owner_call_name,
            tests_by_assertion_token,
            tests_by_file_stem,
            tests_by_crate_root_file,
            tests_by_import_token,
            function_name_counts,
            name_module_candidates,
            inherent_helper_reach: Mutex::new(BTreeMap::new()),
            helper_walk: HelperWalkMemo::default(),
            owner_named_cache: Mutex::new(BTreeMap::new()),
            same_module_cache: Mutex::new(BTreeMap::new()),
            source_digest_cache: Mutex::new(BTreeMap::new()),
            evidence_functions_by_line_cache: Mutex::new(BTreeMap::new()),
            parsed_sources: Mutex::new(BTreeMap::new()),
            other_function_pin_decisions: Mutex::new(std::collections::HashMap::new()),
            default_unit_test_files: Mutex::new(BTreeMap::new()),
            private_visibility: Default::default(),
            inline_unit_layouts: Default::default(),
            owner_lookups: Mutex::new(BTreeMap::new()),
            fixture_names: Mutex::new(BTreeMap::new()),
            transitive_reach: crate::analysis::classify::TransitiveReachIndex::new(index),
            type_mentions: OnceLock::new(),
            unresolved_reach: Mutex::new(BTreeMap::new()),
            unseen_reach_names: OnceLock::new(),
            shared_grips: Mutex::new(SharedGrips::default()),
            pin_syntax: crate::analysis::classify::OwnerPinSyntax::default(),
            pass_filesystem_currentness,
        })
    }

    /// The name graph is candidate evidence, not the receiver authority for
    /// its last hop. Check the bounded same-file chain against executable
    /// receiver syntax, including an inherent method used as the entry.
    /// Unsupported cross-file/parameter/field flow remains unestablished.
    pub(in crate::analysis::test_grip_evidence) fn inherent_helper_reaches_owner(
        &self,
        test_index: usize,
        owner: &FunctionSummary,
    ) -> bool {
        let key = (test_index, owner.id.0.clone());
        if let Some(answer) = memo(&self.inherent_helper_reach).get(&key) {
            return *answer;
        }
        let answer = self.tests.get(test_index).is_some_and(|test| {
            inherent_helper_path_reaches_owner_with_memo(
                HelperWalkCaller::test(test.test),
                test.test,
                owner,
                self.index,
                HELPER_OWNER_CALL_GRAPH_MAX_HOPS,
                &mut BTreeSet::new(),
                &self.helper_walk,
            )
        });
        memo(&self.inherent_helper_reach).insert(key, answer);
        answer
    }

    /// Identifier mentions by tests and test-reached production code, for
    /// the trait-dispatch reach check (#5411).
    pub(in crate::analysis::test_grip_evidence) fn type_mentions(
        &self,
    ) -> &crate::analysis::test_grip_evidence::reach_limit::TypeMentionIndex {
        self.type_mentions.get_or_init(|| {
            crate::analysis::test_grip_evidence::reach_limit::TypeMentionIndex::build(self)
        })
    }

    /// Whether the type-mention table was built in this pass.
    #[cfg(test)]
    pub(in crate::analysis::test_grip_evidence) fn type_mentions_built(&self) -> bool {
        self.type_mentions.get().is_some()
    }

    /// Which owners something could run without a test naming them, from
    /// one workspace scan shared by every seam that needs it.
    pub(in crate::analysis::test_grip_evidence) fn unseen_reach_names(
        &self,
    ) -> &crate::analysis::classify::UnseenReachNames {
        self.unseen_reach_names
            .get_or_init(|| crate::analysis::classify::UnseenReachNames::build(self.index))
    }

    pub(in crate::analysis::test_grip_evidence) fn unresolved_reach_cached(
        &self,
        owner_id: &str,
    ) -> Option<Option<(String, StaticLimitKind)>> {
        memo(&self.unresolved_reach).get(owner_id).cloned()
    }

    pub(in crate::analysis::test_grip_evidence) fn cache_unresolved_reach(
        &self,
        owner_id: String,
        evidence: Option<(String, StaticLimitKind)>,
    ) {
        memo(&self.unresolved_reach).insert(owner_id, evidence);
    }

    /// The single evidence-role function in `path` named `name` that starts
    /// at `start_line`, or `None` when there is none or more than one.
    ///
    /// The answer depends only on the test, never on the seam, but every
    /// seam x related-test pair used to scan the whole file's function list.
    /// On a file with thousands of inline tests that made `review-comments`
    /// run for 19 minutes on a 505-line diff of this repository. The file's
    /// functions are grouped by start line once, then each lookup reads one
    /// short bucket.
    pub(in crate::analysis::test_grip_evidence) fn unique_evidence_function(
        &self,
        path: &Path,
        name: &str,
        start_line: usize,
    ) -> Option<&'a FunctionSummary> {
        let (path, facts) = self.index.files().get_key_value(path)?;
        let mut cache = memo(&self.evidence_functions_by_line_cache);
        let by_line = cache.entry(path.as_path()).or_insert_with(|| {
            let mut by_line: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
            for (position, function) in facts.functions.iter().enumerate() {
                if function.source_role.is_evidence_role() {
                    by_line
                        .entry(function.start_line)
                        .or_default()
                        .push(position);
                }
            }
            by_line
        });
        let mut matches = by_line
            .get(&start_line)?
            .iter()
            .filter_map(|position| facts.functions.get(*position))
            .filter(|function| function.name == name);
        let function = matches.next()?;
        matches.next().is_none().then_some(function)
    }

    /// An observer in a manifest-certified default crate root remains an
    /// inline unit test when its owner moves into another source file.
    /// Custom targets retain the existing cross-file Integration fallback.
    pub(in crate::analysis::test_grip_evidence) fn is_default_unit_test_file(
        &self,
        path: &Path,
    ) -> bool {
        let Some((path, _)) = self.index.files().get_key_value(path) else {
            return false;
        };
        let mut cache = memo(&self.default_unit_test_files);
        *cache
            .entry(path.as_path())
            .or_insert_with(|| self.index.member_crates.is_default_unit_target_root(path))
    }

    /// SHA-256 of an indexed file's source, computed once per context.
    /// The context borrows the index immutably, so the bytes cannot change
    /// while it lives. Without this memo, every seam x related-test pair
    /// re-hashed the whole test file, which dominated cold repo evidence on
    /// files with large inline test modules.
    pub(in crate::analysis::test_grip_evidence) fn indexed_source_digest(
        &self,
        path: &Path,
    ) -> Option<String> {
        let (path, facts) = self.index.files().get_key_value(path)?;
        if let Some(digest) = memo(&self.source_digest_cache).get(path.as_path()) {
            return Some(digest.clone());
        }
        let digest = crate::analysis::facts::source_digest(facts.source.as_bytes());
        memo(&self.source_digest_cache).insert(path.as_path(), digest.clone());
        Some(digest)
    }

    /// `decide` run once per (owner, test, oracle, direct-call mode) identity. The three
    /// references must be the index's own records, so their addresses name
    /// them for the life of this context; `decide` runs outside the lock.
    pub(in crate::analysis::test_grip_evidence) fn other_function_pin_decision(
        &self,
        owner: &FunctionSummary,
        test: &TestSummary,
        oracle: &OracleFact,
        direct_kind: Option<SeamKind>,
        decide: impl FnOnce() -> bool,
    ) -> bool {
        let key = (
            std::ptr::from_ref(owner) as usize,
            std::ptr::from_ref(test) as usize,
            std::ptr::from_ref(oracle) as usize,
            direct_kind,
        );
        if let Some(decision) = memo(&self.other_function_pin_decisions).get(&key) {
            return *decision;
        }
        #[cfg(test)]
        super::super::PIN_DECISIONS_COMPUTED.with(|count| count.set(count.get() + 1));
        let decision = decide();
        memo(&self.other_function_pin_decisions).insert(key, decision);
        decision
    }

    /// Parser-backed layout for `path`, or `None` on lexical fallback or
    /// parse refusal. Cached once per file until the next window boundary.
    pub(in crate::analysis::test_grip_evidence) fn parsed_test_file(
        &self,
        path: &Path,
    ) -> Option<Arc<ParsedTestFile>> {
        let (path, facts) = self.index.files().get_key_value(path)?;
        if facts.used_lexical_fallback {
            return None;
        }
        if let Some(cached) = memo(&self.parsed_sources).get(path.as_path()) {
            return cached.clone();
        }
        let parsed = parse_clean_source_file(&facts.source)
            .map(|parse| Arc::new(ParsedTestFile::new(parse, &facts.source)));
        memo(&self.parsed_sources).insert(path.as_path(), parsed.clone());
        parsed
    }

    /// Innermost indexed function containing `line` of `file`; the same
    /// answer as [`rust_index::find_owner_function`], from a per-file sorted
    /// lookup built once.
    #[cfg(test)]
    pub(in crate::analysis::test_grip_evidence) fn owner_function(
        &self,
        file: &Path,
        line: usize,
    ) -> Option<&'a FunctionSummary> {
        self.owner_lookup(file)?.owner(line)
    }

    /// Bind evidence to the same definition as the seam producer, including
    /// nested evidence refusals. A matching bare name or physical line cannot
    /// substitute another definition for the seam's normalized owner identity.
    pub(in crate::analysis::test_grip_evidence) fn owner_for_seam(
        &self,
        seam: &RepoSeam,
    ) -> Option<&'a FunctionSummary> {
        let lookup = self.owner_lookup(seam.file())?;
        let owner = lookup.production_owner_at(
            seam.byte_offset(),
            seam.span().is_none().then_some(seam.display_line()),
        )?;
        (owner.id.0.replace('\\', "/") == seam.owner()).then_some(owner)
    }

    fn owner_lookup(&self, file: &Path) -> Option<Arc<rust_index::FileOwnerLookup<'a>>> {
        if let Some(cached) = memo(&self.owner_lookups).get(file).cloned() {
            return cached;
        }
        let lookup = rust_index::find_file_facts(self.index, file).map(|facts| {
            Arc::new(rust_index::FileOwnerLookup::with_source(
                facts.functions.iter(),
                &facts.source,
            ))
        });
        memo(&self.owner_lookups).insert(file.to_path_buf(), lookup.clone());
        lookup
    }

    /// Fixture-shaped function names of an indexed owner file, built once
    /// per file. Empty when `file` is not an exact index key.
    pub(super) fn fixture_names_for_owner_file(&self, file: &'a Path) -> Arc<BTreeSet<String>> {
        if let Some(names) = memo(&self.fixture_names).get(file) {
            return names.clone();
        }
        let names = Arc::new(
            self.index
                .files()
                .get(file)
                .map(super::fixture_names_for_owner_file)
                .unwrap_or_default(),
        );
        memo(&self.fixture_names).insert(file, names.clone());
        names
    }

    pub(super) fn owner_named_indices(&self, owner_name_lower: &str) -> Vec<usize> {
        if owner_name_lower.is_empty() {
            return Vec::new();
        }
        if let Some(indices) = memo(&self.owner_named_cache).get(owner_name_lower) {
            return indices.clone();
        }
        let indices = self
            .name_module_candidates
            .name_candidates(owner_name_lower, self.tests.len())
            .into_iter()
            .filter(|&index| self.tests[index].name_lower.contains(owner_name_lower))
            .collect::<Vec<_>>();
        memo(&self.owner_named_cache).insert(owner_name_lower.to_string(), indices.clone());
        indices
    }

    pub(super) fn same_module_indices(&self, owner_module: &str) -> Vec<usize> {
        if owner_module.is_empty() {
            return Vec::new();
        }
        if let Some(indices) = memo(&self.same_module_cache).get(owner_module) {
            return indices.clone();
        }
        let indices = self
            .name_module_candidates
            .module_candidates(owner_module)
            .into_iter()
            .filter(|&index| {
                self.tests[index]
                    .module_path
                    .as_deref()
                    .is_some_and(|test_module| same_module(owner_module, test_module))
            })
            .collect::<Vec<_>>();
        let indices = if indices.len() > crowded_relation_limit(self.tests.len()) {
            indices
                .into_iter()
                .filter(|&index| {
                    self.tests[index]
                        .module_path
                        .as_deref()
                        .is_some_and(|test_module| close_module(owner_module, test_module))
                })
                .collect()
        } else {
            indices
        };
        memo(&self.same_module_cache).insert(owner_module.to_string(), indices.clone());
        indices
    }
}

#[cfg(test)]
mod candidate_index_tests;

pub(in crate::analysis::test_grip_evidence) type HelperOwnerCallsByFile =
    BTreeMap<PathBuf, BTreeMap<String, BTreeSet<String>>>;
pub(in crate::analysis::test_grip_evidence) type HelperOwnerCallsByName =
    BTreeMap<String, BTreeSet<String>>;
pub(in crate::analysis::test_grip_evidence) type HelperOwnerCallsByModulePath =
    BTreeMap<String, BTreeMap<String, BTreeSet<String>>>;
pub(in crate::analysis::test_grip_evidence) type HelperOwnerCallsByPackage =
    BTreeMap<String, HelperOwnerCallsByName>;
pub(in crate::analysis::test_grip_evidence) type ModuleImportAliasesByFile =
    BTreeMap<PathBuf, BTreeMap<String, ScopedModuleImportAlias>>;
pub(in crate::analysis::test_grip_evidence) type DirectFunctionImportAliasesByFile =
    BTreeMap<PathBuf, BTreeMap<String, ImportedFunctionAlias>>;
pub(in crate::analysis::test_grip_evidence) type ScopedDirectFunctionImportAliasesByFile =
    BTreeMap<PathBuf, BTreeMap<String, ScopedImportedFunctionAlias>>;
pub(in crate::analysis::test_grip_evidence) type ProductionOwnerNamesByPackage =
    BTreeMap<String, BTreeSet<String>>;
pub(in crate::analysis::test_grip_evidence) type OwnerNamesByModulePath =
    BTreeMap<String, BTreeSet<String>>;
pub(in crate::analysis::test_grip_evidence) type OwnerNamesByPackageAndModulePath =
    BTreeMap<String, OwnerNamesByModulePath>;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::analysis::test_grip_evidence) struct ImportedFunctionAlias {
    module_path: String,
    name: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::analysis::test_grip_evidence) struct ScopedImportedFunctionAlias {
    bindings: Vec<ScopedImportedFunctionBinding>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::analysis::test_grip_evidence) struct ScopedModuleImportAlias {
    bindings: Vec<ScopedModuleImportBinding>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ScopedModuleImportBinding {
    module_path: String,
    start_line: usize,
    end_line: usize,
    /// Lines inside nested module bodies are not covered by this import.
    nested_module_lines: Vec<(usize, usize)>,
    /// The owning scope closes part-way through `end_line`, with code after
    /// the closing brace. See `LexicalUseScan::line_closes_scope_midline`.
    end_is_partial: bool,
}

impl ScopedModuleImportAlias {
    /// #3413: resolve the nearest lexically enclosing module binding for
    /// `line`. A nested test module may rebind an alias without discarding
    /// the outer binding, so an outer call keeps its outer target.
    ///
    /// Two same-scope bindings for one alias name different targets that no
    /// static reading can choose between — `#[cfg]`-gated platform imports
    /// are the compiling case — so the alias stays unresolved rather than
    /// crediting whichever import was parsed last. Repeating the same target
    /// is not an ambiguity.
    ///
    /// This runs once per call site per alias during classification, so it
    /// resolves in one pass without allocating.
    pub(in crate::analysis::test_grip_evidence) fn module_path_at(
        &self,
        line: usize,
    ) -> Option<&str> {
        let mut nearest: Option<&ScopedModuleImportBinding> = None;
        let mut ambiguous = false;
        for binding in &self.bindings {
            if binding.start_line > line || line > binding.end_line {
                continue;
            }
            if binding.end_is_partial && line == binding.end_line {
                // The scope closes part-way through this line, so the call may
                // sit either side of the closing brace. Line coordinates cannot
                // tell which, and guessing would credit the wrong owner.
                return None;
            }
            if binding
                .nested_module_lines
                .iter()
                .any(|(first, last)| *first <= line && line <= *last)
            {
                continue;
            }
            match nearest {
                Some(current) if current.start_line > binding.start_line => {}
                Some(current) if current.start_line == binding.start_line => {
                    ambiguous |= current.module_path != binding.module_path;
                }
                _ => {
                    nearest = Some(binding);
                    ambiguous = false;
                }
            }
        }
        let binding = nearest?;
        (!ambiguous).then_some(binding.module_path.as_str())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::analysis::test_grip_evidence) struct ScopedImportedFunctionBinding {
    /// Slash-separated module segments (`pricing/inner`), never `::`.
    pub(in crate::analysis::test_grip_evidence) module_path: String,
    /// The import was written `crate::`-relative, so it resolves against the
    /// crate that compiles the test file, not the owner's package (#14508
    /// review).
    pub(in crate::analysis::test_grip_evidence) crate_relative: bool,
    pub(in crate::analysis::test_grip_evidence) name: String,
    start_line: usize,
    end_line: usize,
    /// Number of enclosing `mod` scopes at the import (#14508 review).
    module_depth: usize,
    /// Lines inside nested module bodies are not covered by this import.
    nested_module_lines: Vec<(usize, usize)>,
    /// The owning scope closes part-way through `end_line`, with code after
    /// the closing brace. See `LexicalUseScan::line_closes_scope_midline`.
    end_is_partial: bool,
}

impl ScopedImportedFunctionAlias {
    pub(in crate::analysis::test_grip_evidence) fn binding_at(
        &self,
        line: usize,
    ) -> Option<&ScopedImportedFunctionBinding> {
        if self
            .bindings
            .iter()
            .any(|binding| binding.end_is_partial && binding.end_line == line)
        {
            // See `ScopedModuleImportAlias::module_path_at`: a scope closing
            // part-way through this line leaves the call unattributable.
            return None;
        }
        let candidates = self
            .bindings
            .iter()
            .filter(|binding| {
                binding.start_line <= line
                    && line <= binding.end_line
                    && !binding
                        .nested_module_lines
                        .iter()
                        .any(|(first, last)| *first <= line && line <= *last)
            })
            .collect::<Vec<_>>();
        let max_start = candidates.iter().map(|binding| binding.start_line).max()?;
        let mut best = candidates
            .into_iter()
            .filter(|binding| binding.start_line == max_start);
        let binding = best.next()?;
        best.next().is_none().then_some(binding)
    }
}

pub(in crate::analysis::test_grip_evidence) struct HelperOwnerCallLookup<'a> {
    helpers: &'a HelperOwnerCallsByFile,
    unique_helpers: &'a HelperOwnerCallsByName,
    qualified_helpers: &'a HelperOwnerCallsByModulePath,
    qualified_helper_modules: &'a QualifiedHelperModules<'a>,
    production_helpers: &'a HelperOwnerCallsByPackage,
    free_helpers: &'a HelperOwnerCallsByFile,
    free_unique_helpers: &'a HelperOwnerCallsByName,
    free_qualified_helpers: &'a HelperOwnerCallsByModulePath,
    free_qualified_helper_modules: &'a QualifiedHelperModules<'a>,
    free_production_helpers: &'a HelperOwnerCallsByPackage,
    local_function_names_by_file: &'a BTreeMap<PathBuf, BTreeSet<String>>,
    direct_helper_import_aliases_by_file: &'a DirectFunctionImportAliasesByFile,
}

pub(in crate::analysis::test_grip_evidence) fn same_file_helper_owner_call_names_for_test(
    test: &TestSummary,
    call_names: &BTreeSet<String>,
    helpers: &HelperOwnerCallsByFile,
    test_scoped_function_names: Option<&BTreeSet<String>>,
    production_owner_names: Option<&BTreeSet<String>>,
) -> BTreeSet<String> {
    if rust_index::is_test_file(&test.file) {
        return BTreeSet::new();
    }
    let Some(file_helpers) = helpers.get(&test.file) else {
        return BTreeSet::new();
    };
    test.calls
        .iter()
        .filter(|call| call_names.contains(&call.name))
        .filter(|call| {
            same_file_unit_production_helper_call_is_allowed(
                call,
                test_scoped_function_names,
                production_owner_names,
            )
        })
        .filter_map(|call| file_helpers.get(&call.name))
        .flat_map(|owner_calls| owner_calls.iter().cloned())
        .collect()
}

/// The free-spelling projection of
/// [`helper_owner_call_names_for_test`]: every arm reads the
/// free-spelling-only table, and the direct-imported arm is skipped —
/// the import target's kind is not established by the call spelling
/// (#6713 review).
pub(in crate::analysis::test_grip_evidence) fn free_spelling_helper_owner_call_names_for_test(
    test: &TestSummary,
    call_names: &BTreeSet<String>,
    lookup: &HelperOwnerCallLookup<'_>,
    module_import_aliases: Option<&BTreeMap<String, ScopedModuleImportAlias>>,
    test_scoped_function_names: Option<&BTreeSet<String>>,
    production_owner_names: Option<&BTreeSet<String>>,
) -> BTreeSet<String> {
    let mut owner_names = helper_owner_call_names_from_qualified_calls(
        &test.calls,
        lookup.free_qualified_helper_modules,
        module_import_aliases,
    );
    // Direct-imported helper edges join the free projection directly:
    // the scoped import binding resolves the callee identity, so the
    // alias's bare call site is that owner's call even when the owner
    // name itself never appears in the call text (#6713 review).
    let local_function_names = lookup.local_function_names_by_file.get(&test.file);
    if let Some(direct_helper_import_aliases) =
        lookup.direct_helper_import_aliases_by_file.get(&test.file)
    {
        for call in test
            .calls
            .iter()
            .filter(|call| !local_function_names.is_some_and(|names| names.contains(&call.name)))
        {
            let Some(imported) = direct_helper_import_aliases.get(&call.name) else {
                continue;
            };
            let Some(helpers) = lookup.free_qualified_helpers.get(&imported.module_path) else {
                continue;
            };
            if let Some(helper_owner_names) = helpers.get(&imported.name) {
                owner_names.extend(helper_owner_names.iter().cloned());
            }
        }
    }
    if let Some(file_helpers) = lookup.free_helpers.get(&test.file) {
        for call in test.calls.iter().filter(|call| {
            call_names.contains(&call.name)
                && same_file_unit_production_helper_call_is_allowed(
                    call,
                    test_scoped_function_names,
                    production_owner_names,
                )
        }) {
            if let Some(helper_owner_names) = file_helpers.get(&call.name) {
                owner_names.extend(helper_owner_names.iter().cloned());
            }
            if let Some(helper_owner_names) = lookup.free_unique_helpers.get(&call.name) {
                owner_names.extend(helper_owner_names.iter().cloned());
            }
        }
    } else {
        owner_names.extend(helper_owner_call_names_from_unique_helpers(
            call_names,
            lookup.free_unique_helpers,
        ));
    }
    owner_names.extend(helper_owner_call_names_from_production_helpers(
        test,
        call_names,
        lookup.free_production_helpers,
        local_function_names,
    ));
    owner_names
}

/// The free-spelling projection of the per-test target-affinity owner
/// names (#6713 review).
pub(in crate::analysis::test_grip_evidence) fn free_spelling_target_affinity_owner_call_names_for_test(
    test: &TestSummary,
    call_names: &BTreeSet<String>,
    free_target_affinity_by_module_path: &QualifiedHelperModules<'_>,
    free_target_affinity_by_package: &HelperOwnerCallsByPackage,
    module_import_aliases: Option<&BTreeMap<String, ScopedModuleImportAlias>>,
    local_function_names: Option<&BTreeSet<String>>,
) -> BTreeSet<String> {
    let mut owner_names = helper_owner_call_names_from_qualified_calls(
        &test.calls,
        free_target_affinity_by_module_path,
        module_import_aliases,
    );
    owner_names.extend(helper_owner_call_names_from_production_helpers(
        test,
        call_names,
        free_target_affinity_by_package,
        local_function_names,
    ));
    owner_names
}

/// Index-wide name and import tables that several context tables read.
/// Each is a pure function of the index; building them once replaces up to
/// four rescans of every source's `use` statements per context.
pub(in crate::analysis::test_grip_evidence) struct SharedIndexTables {
    function_names_by_file: BTreeMap<PathBuf, BTreeSet<String>>,
    local_function_starts_by_file: BTreeMap<PathBuf, BTreeMap<String, Vec<usize>>>,
    module_import_aliases_by_file: ModuleImportAliasesByFile,
    direct_function_import_aliases_by_file: ScopedDirectFunctionImportAliasesByFile,
    unambiguous_production_owner_names_by_package: ProductionOwnerNamesByPackage,
    owner_names_by_module_path: OwnerNamesByModulePath,
    owner_names_by_package_and_module_path: OwnerNamesByPackageAndModulePath,
    production_owner_names: BTreeSet<String>,
}

impl SharedIndexTables {
    pub(in crate::analysis::test_grip_evidence) fn build(index: &RustIndex, fan_out: bool) -> Self {
        let ((module_import_aliases_by_file, direct_function_import_aliases_by_file), rest) =
            rayon::join(
                || {
                    rayon::join(
                        || module_import_aliases_by_file(index, fan_out),
                        || direct_function_import_aliases_by_file(index, fan_out),
                    )
                },
                || {
                    (
                        local_function_names_by_file(index),
                        local_function_starts_by_file(index),
                        unambiguous_production_owner_names_by_package(index),
                        production_owner_names_by_module_path(index),
                        production_owner_names_by_package_and_module_path(index),
                        production_owner_names(index),
                    )
                },
            );
        let (
            function_names_by_file,
            local_function_starts_by_file,
            unambiguous_production_owner_names_by_package,
            owner_names_by_module_path,
            owner_names_by_package_and_module_path,
            production_owner_names,
        ) = rest;
        Self {
            function_names_by_file,
            local_function_starts_by_file,
            module_import_aliases_by_file,
            direct_function_import_aliases_by_file,
            unambiguous_production_owner_names_by_package,
            owner_names_by_module_path,
            owner_names_by_package_and_module_path,
            production_owner_names,
        }
    }
}

/// Helper→owner edges split by call spelling. `free_spelling` keeps only
/// owner names at least one of whose helper-body calls spells a bare or
/// module-qualified free-function call (`name(`, `module::name(`); an edge
/// carried only by a same-named `Type::name(..)` or `value.name(..)` call
/// stays in `any_spelling` alone, so a free owner never matches it
/// (#6713 review). Import-derived edges stay in `any_spelling` only: the
/// import target's kind is not established by the call spelling.
pub(in crate::analysis::test_grip_evidence) struct HelperOwnerCallsByFilePair {
    pub(in crate::analysis::test_grip_evidence) any_spelling: HelperOwnerCallsByFile,
    pub(in crate::analysis::test_grip_evidence) free_spelling: HelperOwnerCallsByFile,
}

pub(in crate::analysis::test_grip_evidence) fn helper_owner_calls_by_file_with_fanout(
    index: &RustIndex,
    shared: &SharedIndexTables,
    allow_fanout_wrappers: bool,
    fan_out: bool,
) -> HelperOwnerCallsByFilePair {
    let mut helpers: HelperOwnerCallsByFile = BTreeMap::new();
    let mut free_helpers: HelperOwnerCallsByFile = BTreeMap::new();
    let SharedIndexTables {
        function_names_by_file,
        direct_function_import_aliases_by_file,
        unambiguous_production_owner_names_by_package,
        owner_names_by_module_path,
        production_owner_names,
        ..
    } = shared;
    let actual_tests = actual_test_keys(index);
    let candidates: Vec<&FunctionSummary> = index
        .functions()
        .iter()
        .filter(|function| {
            !actual_tests.contains(&ActualTestKey {
                file: &function.file,
                name: &function.name,
                start_line: function.start_line,
            })
        })
        .collect();
    let owner_calls_of = |function: &FunctionSummary| {
        let helper_name_lower = function.name.to_ascii_lowercase();
        let local_function_names = function_names_by_file.get(&function.file);
        let external_owner_names =
            rust_index::is_test_file(&function.file).then_some(production_owner_names);
        let free_spelled_names: BTreeSet<String> = function
            .calls
            .iter()
            .filter(|call| call_text_may_call_free_function(&call.text, &call.name))
            .map(|call| call.name.clone())
            .collect();
        let mut owner_calls = function
            .calls
            .iter()
            .filter(|call| {
                // Inspect the complete function for a same-name executable
                // call: the declaration may span multiple captured lines.
                (call.name != function.name
                    || call_text_contains_named_call(&function.body, &call.name))
                    && (helper_name_carries_owner_token(&helper_name_lower, &call.name)
                        || helper_directly_delegates_to_specific_owner(
                            function,
                            call,
                            local_function_names,
                            external_owner_names,
                            allow_fanout_wrappers,
                        ))
                    && call_text_contains_named_call(&call.text, &call.name)
                    // `fn route<helpers: Trait>() { helpers::read() }` calls the
                    // trait's function, not a same-spelled module's (#12891).
                    // Last, because it masks the whole body.
                    && !every_named_call_is_type_parameter_qualified(
                        &function.body,
                        &function.name,
                        &call.name,
                    )
            })
            .map(|call| call.name.clone())
            .collect::<BTreeSet<_>>();
        let mut free_owner_calls: BTreeSet<String> = owner_calls
            .intersection(&free_spelled_names)
            .cloned()
            .collect();
        if let Some(package) = package_scope(&function.file) {
            let imported_owner_calls = strict_direct_imported_owner_calls_for_helper(
                function,
                direct_function_import_aliases_by_file.get(&function.file),
                unambiguous_production_owner_names_by_package.get(&package),
                owner_names_by_module_path,
            );
            owner_calls.extend(imported_owner_calls.iter().cloned());
            // A direct-imported edge is callee-identity-resolved: the
            // scoped import binding pins `module_path::name`, so the
            // alias's bare call site is that owner's call — free-spelling
            // evidence the call text itself cannot show (#6713 review).
            free_owner_calls.extend(imported_owner_calls);
        }
        (owner_calls, free_owner_calls)
    };
    let owner_calls = read_in_order(&candidates, fan_out, |function| owner_calls_of(function));
    for (function, (owner_calls, free_owner_calls)) in candidates.into_iter().zip(owner_calls) {
        if owner_calls.is_empty() {
            continue;
        }
        helpers
            .entry(function.file.clone())
            .or_default()
            .insert(function.name.clone(), owner_calls);
        if !free_owner_calls.is_empty() {
            free_helpers
                .entry(function.file.clone())
                .or_default()
                .insert(function.name.clone(), free_owner_calls);
        }
    }
    extend_helper_owner_calls_through_bounded_graph(&mut helpers);
    extend_free_helper_owner_calls_through_bounded_graph(&mut free_helpers, &helpers);
    HelperOwnerCallsByFilePair {
        any_spelling: helpers,
        free_spelling: free_helpers,
    }
}

/// Extends free-spelling edges through the bounded helper graph with
/// last-hop semantics: helper `A` freely reaches `O` when `A` directly
/// does, or when some intermediate `B` in `A`'s owner calls (any spelling)
/// freely reaches `O` — executing the chain runs `B`, whose free call of
/// `O` the test therefore reaches (#6713 review).
pub(in crate::analysis::test_grip_evidence) fn extend_free_helper_owner_calls_through_bounded_graph(
    free: &mut HelperOwnerCallsByFile,
    any: &HelperOwnerCallsByFile,
) {
    for _ in 1..HELPER_OWNER_CALL_GRAPH_MAX_HOPS {
        let snapshot = free.clone();
        let mut changed = false;
        for (file, file_helpers) in free.iter_mut() {
            let Some(snapshot_helpers) = snapshot.get(file) else {
                continue;
            };
            let Some(any_helpers) = any.get(file) else {
                continue;
            };
            for helper_name in file_helpers.keys().cloned().collect::<Vec<_>>() {
                let Some(owner_calls) = file_helpers.get(&helper_name).cloned() else {
                    continue;
                };
                let mut expanded_owner_calls = owner_calls;
                // Every helper `B` this helper reaches through any spelling
                // executes when the chain runs, so `B`'s free edges carry
                // over; the free spelling of the hop to `B` itself does not
                // matter for whether `B`'s body runs.
                for intermediate in any_helpers.get(&helper_name).into_iter().flatten() {
                    let Some(free_calls) = snapshot_helpers.get(intermediate) else {
                        continue;
                    };
                    for transitive_owner_call in free_calls {
                        if transitive_owner_call != &helper_name
                            && expanded_owner_calls.insert(transitive_owner_call.clone())
                        {
                            changed = true;
                        }
                    }
                }
                file_helpers.insert(helper_name, expanded_owner_calls);
            }
        }
        if !changed {
            break;
        }
    }
}

pub(in crate::analysis::test_grip_evidence) fn strict_direct_imported_owner_calls_for_helper(
    function: &FunctionSummary,
    direct_function_import_aliases: Option<&BTreeMap<String, ScopedImportedFunctionAlias>>,
    unambiguous_production_owner_names: Option<&BTreeSet<String>>,
    owner_names_by_module_path: &OwnerNamesByModulePath,
) -> BTreeSet<String> {
    let owner_calls = direct_imported_owner_calls_for_function(
        function,
        direct_function_import_aliases,
        unambiguous_production_owner_names,
        owner_names_by_module_path,
    );
    if owner_calls.len() == 1 {
        owner_calls
    } else {
        BTreeSet::new()
    }
}

pub(in crate::analysis::test_grip_evidence) fn extend_helper_owner_calls_through_bounded_graph(
    helpers: &mut HelperOwnerCallsByFile,
) {
    for _ in 1..HELPER_OWNER_CALL_GRAPH_MAX_HOPS {
        let snapshot = helpers.clone();
        let mut changed = false;
        for (file, file_helpers) in helpers.iter_mut() {
            let Some(snapshot_helpers) = snapshot.get(file) else {
                continue;
            };
            for helper_name in file_helpers.keys().cloned().collect::<Vec<_>>() {
                let Some(owner_calls) = file_helpers.get(&helper_name).cloned() else {
                    continue;
                };
                let mut expanded_owner_calls = owner_calls.clone();
                for owner_call in owner_calls {
                    let Some(transitive_owner_calls) = snapshot_helpers.get(&owner_call) else {
                        continue;
                    };
                    for transitive_owner_call in transitive_owner_calls {
                        if transitive_owner_call != &helper_name
                            && expanded_owner_calls.insert(transitive_owner_call.clone())
                        {
                            changed = true;
                        }
                    }
                }
                file_helpers.insert(helper_name, expanded_owner_calls);
            }
        }
        if !changed {
            break;
        }
    }
}

pub(in crate::analysis::test_grip_evidence) fn extend_helper_owner_calls_through_bounded_name_graph(
    helpers: &mut HelperOwnerCallsByName,
) {
    for _ in 1..HELPER_OWNER_CALL_GRAPH_MAX_HOPS {
        let snapshot = helpers.clone();
        let mut changed = false;
        for helper_name in helpers.keys().cloned().collect::<Vec<_>>() {
            let Some(owner_calls) = helpers.get(&helper_name).cloned() else {
                continue;
            };
            let mut expanded_owner_calls = owner_calls.clone();
            for owner_call in owner_calls {
                let Some(transitive_owner_calls) = snapshot.get(&owner_call) else {
                    continue;
                };
                for transitive_owner_call in transitive_owner_calls {
                    if transitive_owner_call != &helper_name
                        && expanded_owner_calls.insert(transitive_owner_call.clone())
                    {
                        changed = true;
                    }
                }
            }
            helpers.insert(helper_name, expanded_owner_calls);
        }
        if !changed {
            break;
        }
    }
}

/// Free-spelling counterpart of
/// [`extend_helper_owner_calls_through_bounded_name_graph`] with last-hop
/// semantics: intermediates come from `any` (a hop's own spelling does not
/// change whether its body runs), edges only from `free` (#6713 review).
pub(in crate::analysis::test_grip_evidence) fn extend_free_helper_owner_calls_through_bounded_name_graph(
    free: &mut HelperOwnerCallsByName,
    any: &HelperOwnerCallsByName,
) {
    for _ in 1..HELPER_OWNER_CALL_GRAPH_MAX_HOPS {
        let snapshot = free.clone();
        let mut changed = false;
        for helper_name in free.keys().cloned().collect::<Vec<_>>() {
            let Some(owner_calls) = free.get(&helper_name).cloned() else {
                continue;
            };
            let mut expanded_owner_calls = owner_calls;
            for intermediate in any.get(&helper_name).into_iter().flatten() {
                let Some(free_calls) = snapshot.get(intermediate) else {
                    continue;
                };
                for transitive_owner_call in free_calls {
                    if transitive_owner_call != &helper_name
                        && expanded_owner_calls.insert(transitive_owner_call.clone())
                    {
                        changed = true;
                    }
                }
            }
            free.insert(helper_name, expanded_owner_calls);
        }
        if !changed {
            break;
        }
    }
}

pub(in crate::analysis::test_grip_evidence) fn unambiguous_test_helper_owner_calls_by_name(
    helpers: &HelperOwnerCallsByFile,
) -> HelperOwnerCallsByName {
    let mut by_name: BTreeMap<String, Vec<BTreeSet<String>>> = BTreeMap::new();
    for (file, file_helpers) in helpers {
        if !rust_index::is_test_file(file) {
            continue;
        }
        for (helper_name, owner_calls) in file_helpers {
            by_name
                .entry(helper_name.clone())
                .or_default()
                .push(owner_calls.clone());
        }
    }
    by_name
        .into_iter()
        .filter_map(|(helper_name, owner_sets)| common_helper_owner_calls(helper_name, owner_sets))
        .collect()
}

pub(in crate::analysis::test_grip_evidence) fn helper_owner_calls_by_module_path(
    index: &RustIndex,
    helpers: &HelperOwnerCallsByFile,
) -> HelperOwnerCallsByModulePath {
    helpers
        .iter()
        .filter_map(|(file, file_helpers)| {
            if !rust_index::is_test_file(file) {
                return None;
            }
            let module_path = module_path_for_index(index, file)?.replace('/', "::");
            Some((module_path, file_helpers.clone()))
        })
        .collect()
}

pub(in crate::analysis::test_grip_evidence) fn production_helper_owner_calls_by_package(
    helpers: &HelperOwnerCallsByFile,
) -> HelperOwnerCallsByPackage {
    let by_package = helper_owner_calls_grouped_by_package(helpers);
    by_package
        .into_iter()
        .filter_map(|(package, helper_sets)| {
            let mut helpers = helper_sets
                .into_iter()
                .filter_map(|(helper_name, owner_sets)| {
                    common_helper_owner_calls(helper_name, owner_sets)
                })
                .collect::<HelperOwnerCallsByName>();
            extend_helper_owner_calls_through_bounded_name_graph(&mut helpers);
            (!helpers.is_empty()).then_some((package, helpers))
        })
        .collect()
}

/// The free-spelling counterpart of
/// [`production_helper_owner_calls_by_package`]: owner names every
/// same-named production helper reaches through a free-function call
/// spelling, with the bounded name-graph extension reading intermediate
/// hops from `any` (#6713 review).
pub(in crate::analysis::test_grip_evidence) fn free_production_helper_owner_calls_by_package(
    any: &HelperOwnerCallsByFile,
    free: &HelperOwnerCallsByFile,
) -> HelperOwnerCallsByPackage {
    let by_package = helper_owner_calls_grouped_by_package(free);
    let any_by_package = helper_owner_calls_grouped_by_package(any);
    by_package
        .into_iter()
        .filter_map(|(package, helper_sets)| {
            let mut helpers = helper_sets
                .into_iter()
                .filter_map(|(helper_name, owner_sets)| {
                    common_helper_owner_calls(helper_name, owner_sets)
                })
                .collect::<HelperOwnerCallsByName>();
            let any_helpers = any_by_package
                .get(&package)
                .into_iter()
                .flatten()
                .filter_map(|(helper_name, owner_sets)| {
                    common_helper_owner_calls(helper_name.clone(), owner_sets.clone())
                })
                .collect::<HelperOwnerCallsByName>();
            extend_free_helper_owner_calls_through_bounded_name_graph(&mut helpers, &any_helpers);
            (!helpers.is_empty()).then_some((package, helpers))
        })
        .collect()
}

/// Production helpers' raw owner-call sets grouped by package, before the
/// per-package intersection and bounded-graph extension.
fn helper_owner_calls_grouped_by_package(
    helpers: &HelperOwnerCallsByFile,
) -> BTreeMap<String, BTreeMap<String, Vec<BTreeSet<String>>>> {
    let mut by_package: BTreeMap<String, BTreeMap<String, Vec<BTreeSet<String>>>> = BTreeMap::new();
    for (file, file_helpers) in helpers {
        if rust_index::is_test_file(file) {
            continue;
        }
        let Some(package) = package_scope(file) else {
            continue;
        };
        for (helper_name, owner_calls) in file_helpers {
            by_package
                .entry(package.clone())
                .or_default()
                .entry(helper_name.clone())
                .or_default()
                .push(owner_calls.clone());
        }
    }
    by_package
}

/// The target-affinity helper tables. All read the same per-function
/// direct owner calls, so one pass computes them. The `free_*` tables are
/// the free-spelling projection: owner names at least one of whose
/// contributing calls spells a bare or module-qualified free-function call
/// (#6713 review).
pub(in crate::analysis::test_grip_evidence) struct TargetAffinityOwnerCalls {
    pub(in crate::analysis::test_grip_evidence) by_package: HelperOwnerCallsByPackage,
    pub(in crate::analysis::test_grip_evidence) ambiguous_by_package: HelperOwnerCallsByPackage,
    pub(in crate::analysis::test_grip_evidence) by_module_path: HelperOwnerCallsByModulePath,
    pub(in crate::analysis::test_grip_evidence) free_by_package: HelperOwnerCallsByPackage,
    pub(in crate::analysis::test_grip_evidence) free_by_module_path: HelperOwnerCallsByModulePath,
}

impl TargetAffinityOwnerCalls {
    pub(in crate::analysis::test_grip_evidence) fn build(
        index: &RustIndex,
        shared: &SharedIndexTables,
        fan_out: bool,
    ) -> Self {
        let mut sets_by_package: BTreeMap<String, BTreeMap<String, Vec<BTreeSet<String>>>> =
            BTreeMap::new();
        let mut by_module_path: HelperOwnerCallsByModulePath = BTreeMap::new();
        let mut free_sets_by_package: BTreeMap<String, BTreeMap<String, Vec<BTreeSet<String>>>> =
            BTreeMap::new();
        let mut free_by_module_path: HelperOwnerCallsByModulePath = BTreeMap::new();
        let candidates: Vec<&FunctionSummary> = index
            .functions()
            .iter()
            .filter(|function| {
                !function.source_role.is_evidence_role()
                    && !rust_index::is_test_file(&function.file)
            })
            .collect();
        let owner_calls_of = |function: &FunctionSummary| {
            let package = package_scope(&function.file)?;
            let local_function_names = shared.function_names_by_file.get(&function.file)?;
            let owner_calls = target_affinity_direct_owner_calls_for_function(
                function,
                local_function_names,
                shared.module_import_aliases_by_file.get(&function.file),
                shared
                    .direct_function_import_aliases_by_file
                    .get(&function.file),
                shared
                    .unambiguous_production_owner_names_by_package
                    .get(&package),
                &shared.owner_names_by_module_path,
                shared.owner_names_by_package_and_module_path.get(&package),
            );
            if owner_calls.is_empty() {
                return None;
            }
            let free_spelled_names: BTreeSet<String> = function
                .calls
                .iter()
                .filter(|call| call_text_may_call_free_function(&call.text, &call.name))
                .map(|call| call.name.clone())
                .collect();
            // Text-visible edges keep their free spelling; direct-imported
            // edges are callee-identity-resolved by the scoped import
            // binding, so they join regardless of the alias spelling
            // (#6713 review).
            let free_owner_calls: BTreeSet<String> = owner_calls
                .intersection(&free_spelled_names)
                .cloned()
                .chain(direct_imported_owner_calls_for_function(
                    function,
                    shared
                        .direct_function_import_aliases_by_file
                        .get(&function.file),
                    shared
                        .unambiguous_production_owner_names_by_package
                        .get(&package),
                    &shared.owner_names_by_module_path,
                ))
                .collect();
            Some((package, owner_calls, free_owner_calls))
        };
        let owner_calls = read_in_order(&candidates, fan_out, |function| owner_calls_of(function));
        for (function, found) in candidates.into_iter().zip(owner_calls) {
            let Some((package, owner_calls, free_owner_calls)) = found else {
                continue;
            };
            if let Some(module_path) = module_path_for_index(index, &function.file) {
                let module_path = module_path.replace('/', "::");
                by_module_path
                    .entry(module_path.clone())
                    .or_default()
                    .insert(function.name.clone(), owner_calls.clone());
                if !free_owner_calls.is_empty() {
                    free_by_module_path
                        .entry(module_path)
                        .or_default()
                        .insert(function.name.clone(), free_owner_calls.clone());
                }
            }
            sets_by_package
                .entry(package.clone())
                .or_default()
                .entry(function.name.clone())
                .or_default()
                .push(owner_calls);
            if !free_owner_calls.is_empty() {
                free_sets_by_package
                    .entry(package)
                    .or_default()
                    .entry(function.name.clone())
                    .or_default()
                    .push(free_owner_calls);
            }
        }
        let mut by_package = HelperOwnerCallsByPackage::new();
        let mut ambiguous_by_package = HelperOwnerCallsByPackage::new();
        for (package, helper_sets) in sets_by_package {
            let mut helpers = HelperOwnerCallsByName::new();
            let mut ambiguous = HelperOwnerCallsByName::new();
            for (helper_name, owner_sets) in helper_sets {
                if let Some((name, owners)) =
                    ambiguous_helper_owner_calls(helper_name.clone(), owner_sets.clone())
                {
                    ambiguous.insert(name, owners);
                }
                if let Some((name, owners)) = common_helper_owner_calls(helper_name, owner_sets) {
                    helpers.insert(name, owners);
                }
            }
            if !helpers.is_empty() {
                by_package.insert(package.clone(), helpers);
            }
            if !ambiguous.is_empty() {
                ambiguous_by_package.insert(package, ambiguous);
            }
        }
        let mut free_by_package = HelperOwnerCallsByPackage::new();
        for (package, helper_sets) in free_sets_by_package {
            let mut helpers = HelperOwnerCallsByName::new();
            for (helper_name, owner_sets) in helper_sets {
                if let Some((name, owners)) = common_helper_owner_calls(helper_name, owner_sets) {
                    helpers.insert(name, owners);
                }
            }
            if !helpers.is_empty() {
                free_by_package.insert(package, helpers);
            }
        }
        Self {
            by_package,
            ambiguous_by_package,
            by_module_path,
            free_by_package,
            free_by_module_path,
        }
    }
}

pub(in crate::analysis::test_grip_evidence) fn target_affinity_direct_owner_calls_for_function(
    function: &FunctionSummary,
    local_function_names: &BTreeSet<String>,
    imported_module_aliases: Option<&BTreeMap<String, ScopedModuleImportAlias>>,
    direct_function_import_aliases: Option<&BTreeMap<String, ScopedImportedFunctionAlias>>,
    unambiguous_production_owner_names: Option<&BTreeSet<String>>,
    owner_names_by_module_path: &OwnerNamesByModulePath,
    crate_local_owner_names_by_module_path: Option<&OwnerNamesByModulePath>,
) -> BTreeSet<String> {
    let mut owner_calls = function
        .calls
        .iter()
        .filter(|call| call.name != function.name)
        .filter(|call| supported_helper_owner_call_name(&call.name, local_function_names, None))
        .filter(|call| owner_token_is_specific_enough(&call.name.to_ascii_lowercase()))
        .filter(|call| call_text_contains_named_call(&call.text, &call.name))
        .map(|call| call.name.clone())
        .collect::<BTreeSet<_>>();
    owner_calls.extend(qualified_external_owner_calls_for_function(
        function,
        imported_module_aliases,
        owner_names_by_module_path,
    ));
    owner_calls.extend(direct_imported_owner_calls_for_function(
        function,
        direct_function_import_aliases,
        unambiguous_production_owner_names,
        owner_names_by_module_path,
    ));
    owner_calls.extend(crate_qualified_owner_calls_for_function(
        function,
        crate_local_owner_names_by_module_path,
    ));
    owner_calls
}

pub(in crate::analysis::test_grip_evidence) fn crate_qualified_owner_calls_for_function(
    function: &FunctionSummary,
    crate_local_owner_names_by_module_path: Option<&OwnerNamesByModulePath>,
) -> BTreeSet<String> {
    let Some(crate_local_owner_names_by_module_path) = crate_local_owner_names_by_module_path
    else {
        return BTreeSet::new();
    };
    function
        .calls
        .iter()
        .filter(|call| call.name != function.name)
        .filter(|call| owner_token_is_specific_enough(&call.name.to_ascii_lowercase()))
        .filter(|call| {
            call_text_contains_crate_qualified_owner_call(
                &call.text,
                &call.name,
                crate_local_owner_names_by_module_path,
            )
        })
        .map(|call| call.name.clone())
        .collect()
}

pub(in crate::analysis::test_grip_evidence) fn call_text_contains_crate_qualified_owner_call(
    text: &str,
    call_name: &str,
    owner_names_by_module_path: &OwnerNamesByModulePath,
) -> bool {
    let cleaned = strip_comments_and_strings(text);
    // Every match needs a literal `crate::` after cleaning, so a call without
    // one has no candidate module however many modules the table holds.
    if !cleaned.contains("crate::") {
        return false;
    }
    owner_names_by_module_path
        .iter()
        .any(|(module_path, owner_names)| {
            owner_names.contains(call_name)
                && code_contains_crate_qualified_helper_call(&cleaned, module_path, call_name)
        })
}

pub(in crate::analysis::test_grip_evidence) fn code_contains_crate_qualified_helper_call(
    code: &str,
    module_path: &str,
    helper_name: &str,
) -> bool {
    let pattern = format!("crate::{module_path}::{helper_name}(");
    code.match_indices(&pattern).any(|(start, _)| {
        code[..start]
            .chars()
            .next_back()
            .is_none_or(|before| !is_rust_path_identifier_char(before))
    })
}

pub(in crate::analysis::test_grip_evidence) fn direct_imported_owner_calls_for_function(
    function: &FunctionSummary,
    direct_function_import_aliases: Option<&BTreeMap<String, ScopedImportedFunctionAlias>>,
    unambiguous_production_owner_names: Option<&BTreeSet<String>>,
    owner_names_by_module_path: &OwnerNamesByModulePath,
) -> BTreeSet<String> {
    let Some(direct_function_import_aliases) = direct_function_import_aliases else {
        return BTreeSet::new();
    };
    let Some(unambiguous_production_owner_names) = unambiguous_production_owner_names else {
        return BTreeSet::new();
    };
    function
        .calls
        .iter()
        .filter(|call| call.name != function.name)
        .filter(|call| call_text_contains_named_call(&call.text, &call.name))
        .filter_map(|call| {
            direct_function_import_aliases
                .get(&call.name)
                .and_then(|imported| imported.binding_at(call.line))
        })
        .filter(|imported| unambiguous_production_owner_names.contains(&imported.name))
        .filter(|imported| {
            owner_names_by_module_path
                .get(&imported.module_path)
                .is_some_and(|owner_names| owner_names.contains(&imported.name))
        })
        .filter(|imported| owner_token_is_specific_enough(&imported.name.to_ascii_lowercase()))
        .map(|imported| imported.name.clone())
        .collect()
}

pub(in crate::analysis::test_grip_evidence) fn qualified_external_owner_calls_for_function(
    function: &FunctionSummary,
    imported_module_aliases: Option<&BTreeMap<String, ScopedModuleImportAlias>>,
    owner_names_by_module_path: &OwnerNamesByModulePath,
) -> BTreeSet<String> {
    let Some(imported_module_aliases) = imported_module_aliases else {
        return BTreeSet::new();
    };
    function
        .calls
        .iter()
        .filter(|call| call.name != function.name)
        .filter(|call| owner_token_is_specific_enough(&call.name.to_ascii_lowercase()))
        .filter(|call| {
            call_text_contains_imported_module_owner_call(
                &call.text,
                &call.name,
                imported_module_aliases,
                owner_names_by_module_path,
                call.line,
            )
        })
        .map(|call| call.name.clone())
        .collect()
}

pub(in crate::analysis::test_grip_evidence) fn call_text_contains_imported_module_owner_call(
    text: &str,
    call_name: &str,
    imported_module_aliases: &BTreeMap<String, ScopedModuleImportAlias>,
    owner_names_by_module_path: &OwnerNamesByModulePath,
    line: usize,
) -> bool {
    let cleaned = strip_comments_and_strings(text);
    imported_module_aliases.iter().any(|(alias, scoped)| {
        scoped
            .module_path_at(line)
            .and_then(|module_path| owner_names_by_module_path.get(module_path))
            .is_some_and(|owner_names| owner_names.contains(call_name))
            && code_contains_qualified_helper_call(&cleaned, alias, call_name)
    })
}

pub(in crate::analysis::test_grip_evidence) fn production_owner_names_by_module_path(
    index: &RustIndex,
) -> OwnerNamesByModulePath {
    let mut by_module_path: OwnerNamesByModulePath = BTreeMap::new();
    for function in index.functions().iter().filter(|function| {
        !function.source_role.is_evidence_role() && !rust_index::is_test_file(&function.file)
    }) {
        let Some(module_path) = module_path_for_index(index, &function.file) else {
            continue;
        };
        by_module_path
            .entry(module_path.replace('/', "::"))
            .or_default()
            .insert(function.name.clone());
    }
    by_module_path
}

pub(in crate::analysis::test_grip_evidence) fn production_owner_names_by_package_and_module_path(
    index: &RustIndex,
) -> OwnerNamesByPackageAndModulePath {
    let mut by_package: OwnerNamesByPackageAndModulePath = BTreeMap::new();
    for function in index.functions().iter().filter(|function| {
        !function.source_role.is_evidence_role() && !rust_index::is_test_file(&function.file)
    }) {
        let Some(package) = package_scope(&function.file) else {
            continue;
        };
        let Some(module_path) = module_path_for_index(index, &function.file) else {
            continue;
        };
        by_package
            .entry(package)
            .or_default()
            .entry(module_path.replace('/', "::"))
            .or_default()
            .insert(function.name.clone());
    }
    by_package
}

pub(in crate::analysis::test_grip_evidence) fn module_import_aliases_by_file(
    index: &RustIndex,
    fan_out: bool,
) -> ModuleImportAliasesByFile {
    read_files(index, fan_out, module_import_aliases)
}

pub(in crate::analysis::test_grip_evidence) fn direct_function_import_aliases_by_file(
    index: &RustIndex,
    fan_out: bool,
) -> ScopedDirectFunctionImportAliasesByFile {
    read_files(index, fan_out, direct_function_import_aliases)
}

pub(in crate::analysis::test_grip_evidence) fn direct_helper_import_aliases_by_file(
    index: &RustIndex,
    qualified_helpers: &HelperOwnerCallsByModulePath,
    fan_out: bool,
) -> DirectFunctionImportAliasesByFile {
    let allowed_module_paths = qualified_helpers.keys().cloned().collect::<BTreeSet<_>>();
    read_files(index, fan_out, |source| {
        direct_helper_import_aliases(source, &allowed_module_paths)
    })
}

pub(in crate::analysis::test_grip_evidence) fn module_import_aliases(
    source: &str,
) -> BTreeMap<String, ScopedModuleImportAlias> {
    let scan = scan_lexical_use_statements(source);
    let mut aliases: BTreeMap<String, ScopedModuleImportAlias> = BTreeMap::new();
    for statement in &scan.statements {
        let mut parsed = BTreeMap::new();
        collect_module_import_aliases_from_use(&statement.text, &mut parsed);
        if parsed.is_empty() {
            continue;
        }
        let end_line = scan.end_line(statement);
        let mut nested_module_lines = nested_module_line_ranges(
            &scan.line_module_depths,
            statement.start_line,
            end_line,
            statement.module_depth,
        );
        // An inline `mod nested { call(); }` opening line records the
        // parent depth before its brace, so the depth ranges alone miss it;
        // mark it nested explicitly (fail closed, #3544 review).
        for line in &scan.module_open_lines {
            if statement.start_line <= *line && *line <= end_line {
                nested_module_lines.push((*line, *line));
            }
        }
        for (alias, module_path) in parsed {
            aliases
                .entry(alias)
                .or_insert_with(|| ScopedModuleImportAlias {
                    bindings: Vec::new(),
                })
                .bindings
                .push(ScopedModuleImportBinding {
                    module_path,
                    start_line: statement.start_line,
                    end_line,
                    nested_module_lines: nested_module_lines.clone(),
                    end_is_partial: scan.end_is_partial(end_line),
                });
        }
    }
    aliases
}

pub(in crate::analysis::test_grip_evidence) fn direct_helper_import_aliases(
    source: &str,
    allowed_module_paths: &BTreeSet<String>,
) -> BTreeMap<String, ImportedFunctionAlias> {
    let mut aliases: BTreeMap<String, ImportedFunctionAlias> = BTreeMap::new();
    // #3413: two file-scope imports that bind one alias to different targets
    // are ambiguous — `#[cfg]`-gated platform imports are the compiling case.
    // Keeping the textually last one would credit a helper the call may never
    // reach, so the alias stays unresolved instead.
    let mut conflicting: BTreeSet<String> = BTreeSet::new();
    let mut brace_depth = 0usize;
    for line in source.lines() {
        let line = strip_comments_and_strings(line);
        if brace_depth == 0
            && let Some(import) = line.trim().strip_prefix("use ")
        {
            let mut parsed = BTreeMap::new();
            collect_direct_helper_import_aliases_from_use(
                import.trim(),
                allowed_module_paths,
                &mut parsed,
            );
            for (alias, imported) in parsed {
                match aliases.get(&alias) {
                    Some(existing) if *existing == imported => {}
                    Some(_) => {
                        conflicting.insert(alias);
                    }
                    None => {
                        aliases.insert(alias, imported);
                    }
                }
            }
        }
        brace_depth = update_brace_depth(brace_depth, &line);
    }
    aliases.retain(|alias, _| !conflicting.contains(alias));
    aliases
}

pub(in crate::analysis::test_grip_evidence) fn update_brace_depth(
    mut depth: usize,
    line: &str,
) -> usize {
    for ch in line.chars() {
        match ch {
            '{' => depth = depth.saturating_add(1),
            '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    depth
}

/// One `use` statement together with the lexical scope that owns it.
///
/// #3413: alias resolution needs the enclosing scope, not just the import
/// line, so an outer binding survives a nested test module that rebinds the
/// same alias.
struct LexicalUseStatement {
    /// The statement body after `use ` and before the terminating `;`.
    text: String,
    /// First line of the block that owns this import (1 at file scope).
    start_line: usize,
    /// Brace depth of the owning block (0 at file scope).
    scope_depth: usize,
    module_depth: usize,
    /// Line on which the statement terminated.
    use_line: usize,
    /// Whether the statement's `#[cfg(..)]` attributes leave it compiled.
    /// A definitely-disabled import is never recorded.
    cfg: UseCfg,
}

/// The compile state of one `use` statement, read from the `#[cfg(..)]`
/// attributes written before it (#14508 review).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum UseCfg {
    /// No `cfg` attribute, or every one is constant-true (`test`, `all()`).
    Enabled,
    /// A predicate names a feature or target this reader cannot evaluate,
    /// so whether the import binds is not settled.
    Unsettled,
}

/// Whether a `use` in the masked test body may rebind `name` for the call on
/// `line` in a way line-based import scopes do not show: a glob anywhere in
/// the body, which wins over an import outside it, or an import of the name
/// on the call's own line.
fn body_import_may_rebind(masked: &str, line: usize, name: &str) -> bool {
    let globs = masked
        .split(';')
        .filter_map(|statement| statement.rsplit_once("use "))
        .any(|(_, tree)| tree.trim_end().ends_with(['*', '}']) && tree.contains('*'));
    globs
        || masked.lines().nth(line).is_some_and(|text| {
            text.split(';')
                .filter_map(|statement| statement.rsplit_once("use "))
                .any(|(_, tree)| {
                    tree.split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
                        .any(|word| word == name)
                })
        })
}

/// Whether `body` declares a `const`, `static` or `struct` item named `name`
/// (`const dt: fn(i32) -> i32 = fake;`, `struct dt(i32);`). With `fn`, which
/// the parser facts carry, these are all the item kinds a bare call can name.
/// A braced `struct` binds no value but is read the same way. Items are
/// scoped to their whole block rather than from their line, so any one in the
/// body is read as shadowing; that can only withhold credit.
fn body_declares_value_item(body: &str, name: &str) -> bool {
    let masked = crate::analysis::extract::mask_comments_and_strings(body);
    let mut words = masked
        .split(|ch: char| !(ch.is_alphanumeric() || ch == '_' || ch == '#' || ch == ':'))
        .filter(|word| !word.is_empty())
        .peekable();
    while let Some(word) = words.next() {
        if !matches!(word, "const" | "static" | "struct") {
            continue;
        }
        let mut next = words.peek().copied();
        if next == Some("mut") {
            words.next();
            next = words.peek().copied();
        }
        if let Some(next) = next {
            let declared = next.split(':').next().unwrap_or(next);
            let declared = declared.strip_prefix("r#").unwrap_or(declared);
            if declared == name {
                return true;
            }
        }
    }
    false
}

/// Split the leading `#[..]` attributes off a trimmed code line, returning
/// them and the rest of the line. An attribute that does not close on the
/// line is all attribute text.
fn split_leading_attributes(line: &str) -> (&str, &str) {
    let mut rest = line;
    let mut taken = 0;
    while rest.starts_with("#[") {
        let mut depth = 0usize;
        let mut end = None;
        for (at, ch) in rest.char_indices() {
            match ch {
                '[' => depth += 1,
                ']' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        end = Some(at + 1);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(end) = end else {
            return (line, "");
        };
        let after = rest[end..].trim_start();
        taken = line.len() - after.len();
        rest = after;
    }
    (&line[..taken], rest)
}

/// The compile state the `#[cfg(..)]` attributes in `attributes` give the
/// item after them: `None` when one is constant-false, so the item does not
/// exist. Only constant predicates are decided (`test`, `any()`, `all()`,
/// `not(..)` over those).
fn use_attributes_cfg(attributes: &str) -> Option<UseCfg> {
    let mut state = UseCfg::Enabled;
    let mut rest = attributes;
    while let Some(at) = rest.find("#[") {
        rest = &rest[at + 2..];
        let (attribute, after) = match rest.find(']') {
            Some(end) if rest[..end].matches('[').count() == 0 => (&rest[..end], &rest[end + 1..]),
            _ => (rest, ""),
        };
        rest = after;
        let attribute = attribute.trim();
        // `cfg_attr(pred, cfg(..))` can expand to a gate that removes the
        // import; this reader does not evaluate the expansion, so the binding
        // is unsettled and refuses the alias (#14508 review).
        if attribute
            .strip_prefix("cfg_attr")
            .is_some_and(|rest| rest.trim_start().starts_with('('))
        {
            state = UseCfg::Unsettled;
            continue;
        }
        let Some(predicate) = attribute
            .strip_prefix("cfg")
            .map(str::trim_start)
            .and_then(|inner| inner.strip_prefix('('))
            .and_then(|inner| inner.trim_end().strip_suffix(')'))
        else {
            continue;
        };
        match crate::analysis::classify::cfg_predicate(predicate.trim()) {
            Some(false) => return None,
            Some(true) => {}
            None => state = UseCfg::Unsettled,
        }
    }
    Some(state)
}

struct LexicalUseScan {
    statements: Vec<LexicalUseStatement>,
    line_depths_after: Vec<usize>,
    /// Per line: a `}` closed a scope and code still follows it on that line
    /// (`} run();`). A call on such a line may precede or follow the brace,
    /// and line coordinates alone cannot say which.
    line_closes_scope_midline: Vec<bool>,
    line_module_depths: Vec<usize>,
    /// Lines where a `mod` scope opened. The depth vector records the
    /// pre-line depth, so an inline `mod nested { call(); }` body keeps the
    /// parent depth on its opening line; those lines are ambiguous for
    /// line-based alias resolution (#3544 review).
    module_open_lines: Vec<usize>,
}

impl LexicalUseScan {
    fn end_line(&self, statement: &LexicalUseStatement) -> usize {
        if statement.scope_depth == 0 {
            return usize::MAX;
        }
        self.line_depths_after
            .iter()
            .enumerate()
            .skip(statement.use_line - 1)
            .find_map(|(index, depth)| (*depth < statement.scope_depth).then_some(index + 1))
            .unwrap_or(self.line_depths_after.len())
    }

    fn end_is_partial(&self, end_line: usize) -> bool {
        end_line
            .checked_sub(1)
            .and_then(|index| self.line_closes_scope_midline.get(index))
            .copied()
            .unwrap_or(false)
    }
}

/// Collect every `use` statement with its owning lexical scope.
///
/// This is the single lexical owner for import ancestry in this module:
/// module aliases and direct function aliases both resolve against it, so
/// nested-scope behavior cannot drift between the two.
fn scan_lexical_use_statements(source: &str) -> LexicalUseScan {
    let mut statements = Vec::new();
    let mut line_depths_after = Vec::new();
    let mut line_closes_scope_midline = Vec::new();
    let mut scope_starts = vec![1usize];
    let mut module_scopes = vec![false];
    let mut module_open_lines: Vec<usize> = Vec::new();
    let mut line_module_depths = Vec::new();
    let mut pending_use: Option<(usize, usize, usize, String, Option<UseCfg>)> = None;
    // `#[..]` attributes written on lines before the next item.
    let mut pending_attributes = String::new();
    let mut attribute_open = false;
    let mut brace_depth = 0usize;
    for (line_index, line) in source.lines().enumerate() {
        let line = strip_comments_and_strings(line);
        let line_number = line_index + 1;
        let scope_start = scope_starts[brace_depth];
        let module_depth = module_scopes.iter().filter(|scope| **scope).count();
        line_module_depths.push(module_depth);
        let trimmed = line.trim();
        let mut is_use_fragment = false;
        if pending_use.is_some()
            && [
                "use ", "fn ", "pub ", "mod ", "impl ", "struct ", "enum ", "const ", "static ",
                "type ", "#[",
            ]
            .iter()
            .any(|prefix| trimmed.starts_with(prefix))
        {
            pending_use = None;
        }
        // A `#[cfg(..)]` written before the import, on its own line or on the
        // `use` line itself, decides whether the import exists (#14508
        // review).
        let (line_attributes, item) = split_leading_attributes(trimmed);
        if let Some((start_line, scope_depth, use_module_depth, import, cfg)) = pending_use.as_mut()
        {
            is_use_fragment = true;
            import.push(' ');
            import.push_str(trimmed);
            if trimmed.contains(';') {
                let text = import
                    .split_once(';')
                    .map_or(import.as_str(), |(head, _)| head)
                    .to_string();
                if let Some(cfg) = *cfg {
                    statements.push(LexicalUseStatement {
                        text,
                        start_line: *start_line,
                        scope_depth: *scope_depth,
                        module_depth: *use_module_depth,
                        use_line: line_number,
                        cfg,
                    });
                }
                pending_use = None;
            }
        } else if let Some(import) = item.strip_prefix("use ") {
            is_use_fragment = true;
            pending_attributes.push_str(line_attributes);
            let cfg = use_attributes_cfg(&pending_attributes);
            if import.contains(';') {
                let text = import
                    .split_once(';')
                    .map_or(import, |(head, _)| head)
                    .to_string();
                if let Some(cfg) = cfg {
                    statements.push(LexicalUseStatement {
                        text,
                        start_line: scope_start,
                        scope_depth: brace_depth,
                        module_depth,
                        use_line: line_number,
                        cfg,
                    });
                }
            } else {
                pending_use = Some((
                    scope_start,
                    brace_depth,
                    module_depth,
                    import.to_string(),
                    cfg,
                ));
            }
        }
        if attribute_open {
            // A multi-line attribute's body: keep the marker until it closes.
            attribute_open = !trimmed.ends_with(']');
        } else if !line_attributes.is_empty() && item.is_empty() {
            if line_attributes.len() == trimmed.len() && !trimmed.ends_with(']') {
                // `#[cfg(any(` continues on later lines; the reader does not
                // join them, so the item after it is not settled.
                pending_attributes.push_str("#[cfg(unread)]");
                attribute_open = true;
            } else {
                pending_attributes.push_str(line_attributes);
            }
        } else if !trimmed.is_empty() {
            pending_attributes.clear();
        }
        let lexical_suffix = if is_use_fragment {
            line.split_once(';').map_or("", |(_, suffix)| suffix)
        } else {
            &line
        };
        let mut last_scope_close = None;
        let mut segment = String::new();
        for (index, ch) in lexical_suffix.chars().enumerate() {
            match ch {
                '{' => {
                    brace_depth = brace_depth.saturating_add(1);
                    scope_starts.push(line_number);
                    let declares_module = segment_declares_module(&segment);
                    module_scopes.push(declares_module);
                    if declares_module && module_open_lines.last() != Some(&line_number) {
                        module_open_lines.push(line_number);
                    }
                    segment.clear();
                }
                '}' if brace_depth > 0 => {
                    brace_depth -= 1;
                    scope_starts.pop();
                    module_scopes.pop();
                    last_scope_close = Some(index);
                }
                ';' => segment.clear(),
                _ => segment.push(ch),
            }
        }
        // A bare statement terminator after the brace carries no call, so it
        // does not make the line ambiguous.
        line_closes_scope_midline.push(last_scope_close.is_some_and(|index| {
            lexical_suffix
                .chars()
                .skip(index + 1)
                .any(|ch| !ch.is_whitespace() && ch != ';')
        }));
        line_depths_after.push(brace_depth);
    }
    LexicalUseScan {
        statements,
        line_depths_after,
        line_closes_scope_midline,
        line_module_depths,
        module_open_lines,
    }
}

pub(in crate::analysis::test_grip_evidence) fn direct_function_import_aliases(
    source: &str,
) -> BTreeMap<String, ScopedImportedFunctionAlias> {
    let scan = scan_lexical_use_statements(source);
    let mut aliases: BTreeMap<String, ScopedImportedFunctionAlias> = BTreeMap::new();
    for statement in &scan.statements {
        let Some(parsed) =
            collect_direct_function_import_aliases_from_use_unambiguous(&statement.text)
        else {
            continue;
        };
        if parsed.is_empty() {
            continue;
        }
        let end_line = scan.end_line(statement);
        let mut nested_module_lines = nested_module_line_ranges(
            &scan.line_module_depths,
            statement.start_line,
            end_line,
            statement.module_depth,
        );
        // An inline `mod nested { call(); }` opening line records the
        // parent depth before its brace, so the depth ranges alone miss it;
        // mark it nested explicitly (fail closed, #3544 review).
        for line in &scan.module_open_lines {
            if statement.start_line <= *line && *line <= end_line {
                nested_module_lines.push((*line, *line));
            }
        }
        for (alias, imported) in parsed {
            aliases
                .entry(alias)
                .or_insert_with(|| ScopedImportedFunctionAlias {
                    bindings: Vec::new(),
                })
                .bindings
                .push(ScopedImportedFunctionBinding {
                    module_path: imported.module_path,
                    crate_relative: true,
                    name: imported.name,
                    start_line: statement.start_line,
                    end_line,
                    module_depth: statement.module_depth,
                    nested_module_lines: nested_module_lines.clone(),
                    end_is_partial: scan.end_is_partial(end_line),
                });
        }
    }
    aliases
}

fn segment_declares_module(segment: &str) -> bool {
    segment
        .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .any(|token| token == "mod")
}

fn nested_module_line_ranges(
    line_module_depths: &[usize],
    start_line: usize,
    end_line: usize,
    module_depth: usize,
) -> Vec<(usize, usize)> {
    let last_line = end_line.min(line_module_depths.len());
    let mut ranges = Vec::new();
    let mut open: Option<(usize, usize)> = None;
    for line in start_line..=last_line {
        if line_module_depths[line - 1] == module_depth {
            if let Some(range) = open.take() {
                ranges.push(range);
            }
        } else {
            match open.as_mut() {
                Some((_, last)) => *last = line,
                None => open = Some((line, line)),
            }
        }
    }
    if let Some(range) = open {
        ranges.push(range);
    }
    ranges
}

fn collect_direct_function_import_aliases_from_use_unambiguous(
    import: &str,
) -> Option<BTreeMap<String, ImportedFunctionAlias>> {
    let import = import.trim_end_matches(';').trim();
    let mut aliases = BTreeMap::new();
    if let Some((base, rest)) = import.split_once("::{") {
        let module_path = normalize_module_import_path(base)?;
        let body = rest.strip_suffix('}')?;
        for item in body.split(',').map(str::trim) {
            if item.contains("::") || item.contains('{') || item.contains('}') {
                continue;
            }
            let mut candidate = BTreeMap::new();
            collect_direct_function_import_alias(item, &module_path, &mut candidate);
            for (alias, imported) in candidate {
                if aliases.insert(alias, imported).is_some() {
                    return None;
                }
            }
        }
        return Some(aliases);
    }
    let (module_path, item) = import.rsplit_once("::")?;
    let module_path = normalize_module_import_path(module_path)?;
    collect_direct_function_import_alias(item.trim(), &module_path, &mut aliases);
    Some(aliases)
}

pub(in crate::analysis::test_grip_evidence) fn collect_module_import_aliases_from_use(
    import: &str,
    aliases: &mut BTreeMap<String, String>,
) {
    let import = import.trim_end_matches(';').trim();
    if let Some((base, rest)) = import.split_once("::{") {
        let Some(module_path) = normalize_module_import_path(base) else {
            return;
        };
        let Some(body) = rest.strip_suffix('}') else {
            return;
        };
        for item in body.split(',').map(str::trim) {
            if item == "self" {
                if let Some(alias) = module_path.rsplit("::").next() {
                    aliases.insert(alias.to_string(), module_path.clone());
                }
            } else if let Some(alias) = item.strip_prefix("self as ").map(str::trim)
                && !alias.is_empty()
            {
                aliases.insert(alias.to_string(), module_path.clone());
            }
        }
        return;
    }

    let (path, alias) = match import.split_once(" as ") {
        Some((path, alias)) => (path.trim(), Some(alias.trim())),
        None => (import, None),
    };
    let Some(module_path) = normalize_module_import_path(path) else {
        return;
    };
    let alias = alias
        .filter(|alias| !alias.is_empty())
        .or_else(|| module_path.rsplit("::").next());
    if let Some(alias) = alias {
        aliases.insert(alias.to_string(), module_path);
    }
}

pub(in crate::analysis::test_grip_evidence) fn collect_direct_helper_import_aliases_from_use(
    import: &str,
    allowed_module_paths: &BTreeSet<String>,
    aliases: &mut BTreeMap<String, ImportedFunctionAlias>,
) {
    let import = import.trim_end_matches(';').trim();
    if let Some((base, rest)) = import.split_once("::{") {
        let Some(module_path) = normalize_helper_module_import_path(base, allowed_module_paths)
        else {
            return;
        };
        let Some(body) = rest.strip_suffix('}') else {
            return;
        };
        for item in body.split(',').map(str::trim) {
            collect_direct_function_import_alias(item, &module_path, aliases);
        }
        return;
    }
    let Some((module_path, item)) = import.rsplit_once("::") else {
        return;
    };
    let Some(module_path) = normalize_helper_module_import_path(module_path, allowed_module_paths)
    else {
        return;
    };
    collect_direct_function_import_alias(item.trim(), &module_path, aliases);
}

pub(in crate::analysis::test_grip_evidence) fn collect_direct_function_import_alias(
    item: &str,
    module_path: &str,
    aliases: &mut BTreeMap<String, ImportedFunctionAlias>,
) {
    if item.is_empty() || item == "self" || item == "*" {
        return;
    }
    if item.starts_with("self as ") {
        return;
    }
    let (name, alias) = match item.split_once(" as ") {
        Some((name, alias)) => (name.trim(), Some(alias.trim())),
        None => (item.trim(), None),
    };
    if name.is_empty() || name == "self" || name == "*" {
        return;
    }
    let alias = alias.filter(|alias| !alias.is_empty()).unwrap_or(name);
    aliases.insert(
        alias.to_string(),
        ImportedFunctionAlias {
            module_path: module_path.to_string(),
            name: name.to_string(),
        },
    );
}

pub(in crate::analysis::test_grip_evidence) fn normalize_helper_module_import_path(
    path: &str,
    allowed_module_paths: &BTreeSet<String>,
) -> Option<String> {
    let path = path.trim().strip_prefix("crate::").unwrap_or(path).trim();
    if path.is_empty()
        || path.starts_with("self::")
        || path.starts_with("super::")
        || path.starts_with("::")
    {
        return None;
    }
    allowed_module_paths
        .contains(path)
        .then(|| path.to_string())
}

pub(in crate::analysis::test_grip_evidence) fn normalize_module_import_path(
    path: &str,
) -> Option<String> {
    let path = path.trim().strip_prefix("crate::")?.trim();
    if path.is_empty() || path.starts_with("super::") || path.starts_with("self::") {
        return None;
    }
    Some(path.to_string())
}

/// Normalize the module path of a direct function import for the owner-alias
/// table (#14508). Unlike [`normalize_module_import_path`], this accepts an
/// external package path (`subject::pricing`) as well as a crate-relative one
/// (`crate::pricing`), because an integration test imports the library by its
/// package name. `crate` alone is the crate root (empty path).
///
/// Segments are normalized to `/` on both sides of the comparison: the
/// owner's module path comes from `module_path_for_index`, which joins with
/// `/`, while the import is written with `::`. Without one representation a
/// nested owner (`pricing/inner`) never matched its `crate::pricing::inner`
/// import (#14508 review).
fn normalize_direct_owner_module_path(path: &str) -> Option<OwnerModulePath> {
    let path = path.trim();
    if path == "crate" {
        return Some(OwnerModulePath {
            module_path: String::new(),
            crate_relative: true,
        });
    }
    if let Some(rest) = path.strip_prefix("crate::") {
        let rest = rest.trim();
        return (!rest.is_empty()).then(|| OwnerModulePath {
            module_path: rest.replace("::", "/"),
            crate_relative: true,
        });
    }
    if path.is_empty()
        || path.starts_with("self::")
        || path.starts_with("super::")
        || path.starts_with("::")
    {
        return None;
    }
    Some(OwnerModulePath {
        module_path: path.replace("::", "/"),
        crate_relative: false,
    })
}

/// A direct-owner import's module path, normalized to `/` segments, plus
/// whether it was written `crate::`-relative (#14508 review).
#[derive(Clone, Debug, Eq, PartialEq)]
struct OwnerModulePath {
    module_path: String,
    crate_relative: bool,
}

/// An imported owner function alias before it is scoped to a call line.
#[derive(Clone, Debug, Eq, PartialEq)]
struct OwnerImportedFunctionAlias {
    module_path: String,
    crate_relative: bool,
    name: String,
}

fn collect_direct_owner_import_aliases_from_use(
    import: &str,
) -> Option<BTreeMap<String, OwnerImportedFunctionAlias>> {
    let import = import.trim_end_matches(';').trim();
    let mut aliases = BTreeMap::new();
    if let Some((base, rest)) = import.split_once("::{") {
        let module = normalize_direct_owner_module_path(base)?;
        let body = rest.strip_suffix('}')?;
        for item in body.split(',').map(str::trim) {
            if item.contains("::") || item.contains('{') || item.contains('}') {
                continue;
            }
            collect_owner_function_alias(item, &module, &mut aliases);
        }
        return Some(aliases);
    }
    let (module_path, item) = import.rsplit_once("::")?;
    let module = normalize_direct_owner_module_path(module_path)?;
    collect_owner_function_alias(item.trim(), &module, &mut aliases);
    Some(aliases)
}

fn collect_owner_function_alias(
    item: &str,
    module: &OwnerModulePath,
    aliases: &mut BTreeMap<String, OwnerImportedFunctionAlias>,
) {
    let mut parsed = BTreeMap::new();
    collect_direct_function_import_alias(item, &module.module_path, &mut parsed);
    for (alias, imported) in parsed {
        aliases.insert(
            alias,
            OwnerImportedFunctionAlias {
                module_path: imported.module_path,
                crate_relative: module.crate_relative,
                name: imported.name,
            },
        );
    }
}

/// Scoped direct-import aliases for the owner-call relation (#14508). This is
/// the same shape as [`direct_function_import_aliases`] but accepts external
/// package paths, so `use subject::owner as alias;` resolves as well as
/// `use crate::owner as alias;`.
pub(in crate::analysis::test_grip_evidence) fn direct_owner_import_aliases(
    source: &str,
) -> BTreeMap<String, ScopedImportedFunctionAlias> {
    let scan = scan_lexical_use_statements(source);
    let mut aliases: BTreeMap<String, ScopedImportedFunctionAlias> = BTreeMap::new();
    for statement in &scan.statements {
        let end_line = scan.end_line(statement);
        let mut nested_module_lines = nested_module_line_ranges(
            &scan.line_module_depths,
            statement.start_line,
            end_line,
            statement.module_depth,
        );
        for line in &scan.module_open_lines {
            if statement.start_line <= *line && *line <= end_line {
                nested_module_lines.push((*line, *line));
            }
        }
        // A `#[cfg]`-gated import this reader cannot settle may or may not
        // bind the alias, so it is recorded like an unsupported path: it
        // shadows every outer binding and never matches an owner (#14508
        // review).
        let parsed = match statement.cfg {
            UseCfg::Enabled => collect_direct_owner_import_aliases_from_use(&statement.text),
            UseCfg::Unsettled => None,
        };
        let Some(parsed) = parsed else {
            // A nearer import that binds the same spelling but names an
            // unsupported module path (`self::`, `super::`, `::`) still
            // shadows an outer owner alias. Record a binding that can never
            // match an owner module, so the call fails closed (#14508 review).
            for alias in use_statement_alias_names(&statement.text) {
                aliases
                    .entry(alias)
                    .or_insert_with(|| ScopedImportedFunctionAlias {
                        bindings: Vec::new(),
                    })
                    .bindings
                    .push(ScopedImportedFunctionBinding {
                        module_path: String::new(),
                        crate_relative: false,
                        name: String::new(),
                        start_line: statement.start_line,
                        end_line,
                        module_depth: statement.module_depth,
                        nested_module_lines: nested_module_lines.clone(),
                        end_is_partial: scan.end_is_partial(end_line),
                    });
            }
            continue;
        };
        if parsed.is_empty() {
            continue;
        }
        for (alias, imported) in parsed {
            aliases
                .entry(alias)
                .or_insert_with(|| ScopedImportedFunctionAlias {
                    bindings: Vec::new(),
                })
                .bindings
                .push(ScopedImportedFunctionBinding {
                    module_path: imported.module_path,
                    crate_relative: imported.crate_relative,
                    name: imported.name,
                    start_line: statement.start_line,
                    end_line,
                    module_depth: statement.module_depth,
                    nested_module_lines: nested_module_lines.clone(),
                    end_is_partial: scan.end_is_partial(end_line),
                });
        }
    }
    aliases
}

/// The `as` aliases a `use` statement binds, even when its module path is not
/// a supported owner path. A nearer unsupported import still shadows an outer
/// owner alias (#14508 review). A non-aliased import binds the imported name
/// itself, which the bare-call reading already handles.
fn use_statement_alias_names(import: &str) -> Vec<String> {
    let import = import.trim_end_matches(';').trim();
    let items: Vec<&str> = match import.split_once("::{") {
        Some((_, rest)) => rest
            .strip_suffix('}')
            .map(|body| body.split(',').map(str::trim).collect())
            .unwrap_or_default(),
        None => import
            .rsplit_once("::")
            .map(|(_, item)| vec![item.trim()])
            .unwrap_or_default(),
    };
    items
        .into_iter()
        .filter(|item| !item.contains("::") && !item.contains('{') && !item.contains('}'))
        .filter_map(|item| item.split_once(" as ").map(|(_, alias)| alias.trim()))
        .filter(|alias| !alias.is_empty())
        .map(str::to_string)
        .collect()
}

pub(in crate::analysis::test_grip_evidence) fn direct_owner_import_aliases_by_file(
    index: &RustIndex,
    fan_out: bool,
) -> ScopedDirectFunctionImportAliasesByFile {
    read_files(index, fan_out, direct_owner_import_aliases)
}

pub(in crate::analysis::test_grip_evidence) fn unambiguous_production_owner_names_by_package(
    index: &RustIndex,
) -> ProductionOwnerNamesByPackage {
    let mut counts_by_package: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
    for function in index.functions().iter().filter(|function| {
        !function.source_role.is_evidence_role() && !rust_index::is_test_file(&function.file)
    }) {
        let Some(package) = package_scope(&function.file) else {
            continue;
        };
        *counts_by_package
            .entry(package)
            .or_default()
            .entry(function.name.clone())
            .or_default() += 1;
    }
    counts_by_package
        .into_iter()
        .filter_map(|(package, counts)| {
            let names = counts
                .into_iter()
                .filter_map(|(name, count)| (count == 1).then_some(name))
                .collect::<BTreeSet<_>>();
            (!names.is_empty()).then_some((package, names))
        })
        .collect()
}

pub(in crate::analysis::test_grip_evidence) fn local_function_names_by_file(
    index: &RustIndex,
) -> BTreeMap<PathBuf, BTreeSet<String>> {
    let mut names_by_file: BTreeMap<PathBuf, BTreeSet<String>> = BTreeMap::new();
    // #3286: local-name resolution must see cfg(test)-module helpers too —
    // excluding them would misread a helper's call to a sibling test-module
    // function as a potential owner call.
    let actual_tests = actual_test_keys(index);
    for function in index.functions().iter().filter(|function| {
        !actual_tests.contains(&ActualTestKey {
            file: &function.file,
            name: &function.name,
            start_line: function.start_line,
        })
    }) {
        names_by_file
            .entry(function.file.clone())
            .or_default()
            .insert(function.name.clone());
    }
    names_by_file
}

/// Per test file: the start lines of every indexed non-test function, keyed
/// by name. The alias shadow guard needs the declaration's line to tell a
/// same-module (or enclosing-module) function from a sibling module's
/// same-named one (#14508 review).
pub(in crate::analysis::test_grip_evidence) fn local_function_starts_by_file(
    index: &RustIndex,
) -> BTreeMap<PathBuf, BTreeMap<String, Vec<usize>>> {
    let mut starts_by_file: BTreeMap<PathBuf, BTreeMap<String, Vec<usize>>> = BTreeMap::new();
    let actual_tests = actual_test_keys(index);
    for function in index.functions().iter().filter(|function| {
        !actual_tests.contains(&ActualTestKey {
            file: &function.file,
            name: &function.name,
            start_line: function.start_line,
        })
    }) {
        starts_by_file
            .entry(function.file.clone())
            .or_default()
            .entry(function.name.clone())
            .or_default()
            .push(function.start_line);
    }
    starts_by_file
}

/// Borrowed (file, name, start_line) identity of a function that is an
/// actual executable test (`TestFact` member), so graph-admission lookups
/// need no per-function key clones. #3273 widened the function
/// source role to cover plain helpers inside inline `#[cfg(test)]`
/// modules (now the typed `FunctionFact::source_role`, #3531); those
/// helpers are evidence-role, not tests, so
/// helper-graph admission must exclude only real tests (#3286) while
/// seam/production-owner filters keep using the wider role. The
/// start_line component makes the key exact identity rather than a
/// same-file same-name over-exclusion.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct ActualTestKey<'a> {
    file: &'a Path,
    name: &'a str,
    start_line: usize,
}

fn actual_test_keys(index: &RustIndex) -> BTreeSet<ActualTestKey<'_>> {
    index
        .tests()
        .iter()
        .map(|test| ActualTestKey {
            file: test.file.as_path(),
            name: test.name.as_str(),
            start_line: test.start_line,
        })
        .collect()
}

/// Names that can shadow same-file production helpers while resolving test evidence.
///
/// `FunctionFact::source_role` is the parser-owned source-role authority. Reusing it here
/// keeps `cfg(all(..., test))` and future supported test-role forms aligned with seam
/// exclusion instead of maintaining a second lexical cfg scanner.
pub(in crate::analysis::test_grip_evidence) fn test_scoped_function_names_by_file(
    index: &RustIndex,
) -> BTreeMap<PathBuf, BTreeSet<String>> {
    let mut names_by_file: BTreeMap<PathBuf, BTreeSet<String>> = BTreeMap::new();
    for function in index.functions().iter().filter(|function| {
        function.source_role.is_evidence_role() || rust_index::is_test_file(&function.file)
    }) {
        if let Some(names) = names_by_file.get_mut(&function.file) {
            names.insert(function.name.clone());
        } else {
            names_by_file.insert(
                function.file.clone(),
                BTreeSet::from([function.name.clone()]),
            );
        }
    }
    names_by_file
}

pub(in crate::analysis::test_grip_evidence) fn production_owner_names(
    index: &RustIndex,
) -> BTreeSet<String> {
    index
        .functions()
        .iter()
        .filter(|function| {
            !function.source_role.is_evidence_role() && !rust_index::is_test_file(&function.file)
        })
        .map(|function| function.name.clone())
        .collect()
}

pub(in crate::analysis::test_grip_evidence) fn helper_directly_delegates_to_specific_owner(
    function: &FunctionSummary,
    call: &CallFact,
    local_function_names: Option<&BTreeSet<String>>,
    external_owner_names: Option<&BTreeSet<String>>,
    allow_fanout_wrappers: bool,
) -> bool {
    if call.name == function.name {
        return false;
    }
    let Some(local_function_names) = local_function_names else {
        return false;
    };
    let owner_name_lower = call.name.to_ascii_lowercase();
    if !owner_token_is_specific_enough(&owner_name_lower)
        || !supported_helper_owner_call_name(&call.name, local_function_names, external_owner_names)
        || !call_text_routes_directly_to_named_call(&call.text, &call.name)
    {
        return false;
    }

    let mut direct_local_owner_call_names = BTreeSet::new();
    let mut delegates_to_call = false;
    let mut has_disallowed_extra_call = false;
    for candidate in &function.calls {
        if candidate.name == function.name {
            continue;
        }
        if supported_helper_owner_call_name(
            &candidate.name,
            local_function_names,
            external_owner_names,
        ) && call_text_contains_named_call(&candidate.text, &candidate.name)
            && owner_token_is_specific_enough(&candidate.name.to_ascii_lowercase())
        {
            direct_local_owner_call_names.insert(candidate.name.clone());
            delegates_to_call |= candidate.name == call.name
                && candidate.line == call.line
                && candidate.text == call.text;
        } else if candidate.line == call.line
            && !direct_delegate_extra_call_is_allowed(candidate, call)
        {
            has_disallowed_extra_call = true;
        }
    }

    let owner_call_is_unique_or_same_file_fanout = if allow_fanout_wrappers {
        direct_local_owner_call_names.contains(&call.name)
    } else {
        direct_local_owner_call_names.len() == 1
            && direct_local_owner_call_names.contains(&call.name)
    };

    owner_call_is_unique_or_same_file_fanout && delegates_to_call && !has_disallowed_extra_call
}

pub(in crate::analysis::test_grip_evidence) fn call_text_routes_directly_to_named_call(
    text: &str,
    name: &str,
) -> bool {
    let cleaned = strip_comments_and_strings(text);
    cleaned.match_indices(name).any(|(start, _)| {
        let before = cleaned[..start].trim_end();
        let after = &cleaned[start + name.len()..];
        let named_call = after.starts_with("::") || after.trim_start().starts_with('(');
        if !named_call {
            return false;
        }
        direct_call_prefix_is_allowed(before)
    })
}

pub(in crate::analysis::test_grip_evidence) fn direct_call_prefix_is_allowed(prefix: &str) -> bool {
    if prefix.is_empty() || prefix == "return" || prefix.ends_with('=') || prefix.ends_with("=>") {
        return true;
    }
    if direct_delegate_condition_prefix_is_allowed(prefix) {
        return true;
    }
    if direct_receiver_method_prefix_is_allowed(prefix) {
        return true;
    }
    if let Some(macro_name) = direct_delegate_parenthesized_macro_name_before_argument(prefix) {
        return direct_delegate_parenthesized_macro_is_allowed(&macro_name);
    }
    if direct_delegate_block_prefix_is_allowed(prefix) {
        return true;
    }
    if direct_delegate_std_identity_prefix_is_allowed(prefix) {
        return true;
    }
    if direct_delegate_field_initializer_prefix_is_allowed(prefix) {
        return true;
    }
    let Some(open) = prefix.strip_suffix('(') else {
        let Some(open) = prefix.strip_suffix('[') else {
            return false;
        };
        let open = open.trim_end();
        if open.is_empty() || open == "return" || open.ends_with('=') || open.ends_with("=>") {
            return true;
        }
        if let Some(macro_prefix) = open.strip_suffix('!') {
            let macro_name = trailing_rust_identifier(macro_prefix);
            return direct_delegate_container_macro_is_allowed(&macro_name);
        }
        return false;
    };
    let open = open.trim_end();
    if open.is_empty() || open == "return" || open.ends_with('=') || open.ends_with("=>") {
        return true;
    }
    if let Some(macro_prefix) = open.strip_suffix('!') {
        let macro_name = trailing_rust_identifier(macro_prefix);
        return direct_delegate_parenthesized_macro_is_allowed(&macro_name);
    }
    let wrapper_name = direct_delegate_wrapper_name(open);
    direct_delegate_extra_call_is_inert(&wrapper_name)
}

pub(in crate::analysis::test_grip_evidence) fn direct_delegate_condition_prefix_is_allowed(
    prefix: &str,
) -> bool {
    matches!(prefix.trim(), "if" | "if !")
}

pub(in crate::analysis::test_grip_evidence) fn direct_delegate_parenthesized_macro_name_before_argument(
    prefix: &str,
) -> Option<String> {
    let (macro_prefix, argument_prefix) = prefix.rsplit_once("!(")?;
    let macro_name = trailing_rust_identifier(macro_prefix);
    if macro_name.is_empty()
        || !direct_delegate_macro_argument_prefix_is_allowed(&macro_name, argument_prefix)
    {
        return None;
    }
    Some(macro_name)
}

pub(in crate::analysis::test_grip_evidence) fn direct_delegate_macro_argument_prefix_is_allowed(
    macro_name: &str,
    argument_prefix: &str,
) -> bool {
    if argument_prefix
        .chars()
        .all(|ch| ch.is_whitespace() || ch == ',')
    {
        return true;
    }
    direct_delegate_eager_later_argument_macro_is_allowed(macro_name)
        && argument_prefix_has_trailing_top_level_comma(argument_prefix)
}

pub(in crate::analysis::test_grip_evidence) fn direct_delegate_eager_later_argument_macro_is_allowed(
    macro_name: &str,
) -> bool {
    matches!(
        macro_name,
        "assert_eq" | "assert_ne" | "debug_assert_eq" | "debug_assert_ne"
    )
}

pub(in crate::analysis::test_grip_evidence) fn argument_prefix_has_trailing_top_level_comma(
    prefix: &str,
) -> bool {
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut brace_depth = 0usize;
    let mut saw_top_level_comma = false;
    let mut only_ws_after_last_comma = true;

    for ch in prefix.chars() {
        match ch {
            '(' => {
                paren_depth = paren_depth.saturating_add(1);
                only_ws_after_last_comma = false;
            }
            ')' => {
                paren_depth = paren_depth.saturating_sub(1);
                only_ws_after_last_comma = false;
            }
            '[' => {
                bracket_depth = bracket_depth.saturating_add(1);
                only_ws_after_last_comma = false;
            }
            ']' => {
                bracket_depth = bracket_depth.saturating_sub(1);
                only_ws_after_last_comma = false;
            }
            '{' => {
                brace_depth = brace_depth.saturating_add(1);
                only_ws_after_last_comma = false;
            }
            '}' => {
                brace_depth = brace_depth.saturating_sub(1);
                only_ws_after_last_comma = false;
            }
            ',' if paren_depth == 0 && bracket_depth == 0 && brace_depth == 0 => {
                saw_top_level_comma = true;
                only_ws_after_last_comma = true;
            }
            _ => {
                if !ch.is_whitespace() {
                    only_ws_after_last_comma = false;
                }
            }
        }
    }

    saw_top_level_comma && only_ws_after_last_comma
}

pub(in crate::analysis::test_grip_evidence) fn direct_delegate_wrapper_name(open: &str) -> String {
    let open = open.trim_end();
    if let Some((before_turbofish, generic_tail)) = open.rsplit_once("::<")
        && generic_tail.trim_end().ends_with('>')
    {
        return trailing_rust_identifier(before_turbofish);
    }
    trailing_rust_identifier(open)
}

pub(in crate::analysis::test_grip_evidence) fn direct_delegate_block_prefix_is_allowed(
    prefix: &str,
) -> bool {
    let Some(open) = prefix.strip_suffix('{') else {
        return false;
    };
    let open = open.trim_end();
    open.is_empty() || open == "return" || open.ends_with('=') || open.ends_with("=>")
}

pub(in crate::analysis::test_grip_evidence) fn direct_delegate_std_identity_prefix_is_allowed(
    prefix: &str,
) -> bool {
    let Some(open) = prefix.strip_suffix('(') else {
        return false;
    };
    let open = open.trim_end();
    let open = open.strip_prefix("return ").unwrap_or(open).trim_start();
    direct_delegate_std_identity_path_is_allowed(open)
}

pub(in crate::analysis::test_grip_evidence) fn direct_delegate_std_identity_path_is_allowed(
    path: &str,
) -> bool {
    matches!(
        path.trim(),
        "std::convert::identity"
            | "::std::convert::identity"
            | "core::convert::identity"
            | "::core::convert::identity"
    )
}

pub(in crate::analysis::test_grip_evidence) fn direct_delegate_field_initializer_prefix_is_allowed(
    prefix: &str,
) -> bool {
    let Some(before_colon) = prefix.trim_end().strip_suffix(':') else {
        return false;
    };
    let before_colon = before_colon.trim_end();
    let field_name = trailing_rust_identifier(before_colon);
    if field_name.is_empty() {
        return false;
    }
    let before_field = before_colon[..before_colon.len() - field_name.len()].trim_end();
    before_field.is_empty() || before_field.ends_with('{') || before_field.ends_with(',')
}

pub(in crate::analysis::test_grip_evidence) fn direct_receiver_method_prefix_is_allowed(
    prefix: &str,
) -> bool {
    let Some(receiver_prefix) = prefix.strip_suffix('.') else {
        return false;
    };
    let receiver = direct_receiver_method_condition_receiver(receiver_prefix);
    !receiver.is_empty()
        && receiver
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        && receiver
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
}

pub(in crate::analysis::test_grip_evidence) fn direct_receiver_method_condition_receiver(
    prefix: &str,
) -> &str {
    let receiver = prefix.trim();
    if let Some(after_if) = receiver.strip_prefix("if !") {
        return after_if.trim_start();
    }
    if let Some(after_if) = receiver.strip_prefix("if ") {
        return after_if.trim_start();
    }
    receiver
}

pub(in crate::analysis::test_grip_evidence) fn trailing_rust_identifier(text: &str) -> String {
    text.chars()
        .rev()
        .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
        .collect::<String>()
        .chars()
        .rev()
        .collect::<String>()
}

/// Whether the text after a name opens a call: `(`, or a turbofish `::<..>(`.
fn is_call_head(rest: &str) -> bool {
    rest.starts_with('(') || rest.starts_with("::<")
}

/// Whether `body` (a function starting at its `fn` declaration) calls `name`
/// only through paths whose qualifier is one of the function's own generic
/// parameters, such as `fn route<helpers: Foreign>() { helpers::read() }`. A
/// type parameter shadows a same-spelled module, so such a call never reaches
/// the module's function. Unreadable generics answer no (keep the call).
fn every_named_call_is_type_parameter_qualified(
    body: &str,
    function_name: &str,
    name: &str,
) -> bool {
    let masked = crate::analysis::extract::mask_comments_and_strings(body);
    let header = format!("fn {function_name}");
    let word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    // Match the declaration on identifier boundaries so `fn route_more<..>`
    // is not read as `fn route`.
    let Some(at) = masked.match_indices(&header).map(|(at, _)| at).find(|at| {
        !masked[..*at].chars().next_back().is_some_and(word)
            && !masked[at + header.len()..].chars().next().is_some_and(word)
    }) else {
        return false;
    };
    let after_name = masked[at + header.len()..].trim_start();
    if !after_name.starts_with('<') {
        return false;
    }
    let Some((params, _)) = generic_type_parameter_names(after_name) else {
        return false;
    };
    let mut seen = false;
    for (start, _) in masked.match_indices(name) {
        if masked[..start].chars().next_back().is_some_and(word)
            || !is_call_head(masked[start + name.len()..].trim_start())
            || trailing_rust_identifier(masked[..start].trim_end()) == "fn"
        {
            continue;
        }
        seen = true;
        let Some(qualifier) = masked[..start].strip_suffix("::") else {
            return false;
        };
        if !params
            .iter()
            .any(|param| trailing_rust_identifier(qualifier) == param.as_str())
            || qualifier[..qualifier.len() - trailing_rust_identifier(qualifier).len()]
                .ends_with("::")
        {
            return false;
        }
    }
    seen
}

pub(in crate::analysis::test_grip_evidence) fn call_text_contains_named_call(
    text: &str,
    name: &str,
) -> bool {
    // Whole-source masker: callers pass multi-line bodies, and the per-line
    // stripper would truncate at the first `//` and drop later code.
    let text = crate::analysis::extract::mask_comments_and_strings(text);
    text.match_indices(name).any(|(start, _)| {
        let prefix = text[..start].trim_end();
        if trailing_rust_identifier(prefix) == "fn" {
            return false;
        }
        let before = text[..start].chars().next_back();
        if before.is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_') {
            return false;
        }
        let after = &text[start + name.len()..];
        after.starts_with("::") || after.trim_start().starts_with('(')
    })
}

pub(in crate::analysis::test_grip_evidence) fn supported_helper_owner_call_name(
    call_name: &str,
    local_function_names: &BTreeSet<String>,
    external_owner_names: Option<&BTreeSet<String>>,
) -> bool {
    local_function_names.contains(call_name)
        || external_owner_names.is_some_and(|owner_names| owner_names.contains(call_name))
}

pub(in crate::analysis::test_grip_evidence) fn direct_delegate_parenthesized_macro_is_allowed(
    call_name: &str,
) -> bool {
    matches!(
        call_name,
        "assert"
            | "assert_eq"
            | "assert_ne"
            | "debug_assert_eq"
            | "debug_assert_ne"
            | "assert_matches"
            | "dbg"
            | "format"
            | "format_args"
            | "matches"
    )
}

pub(in crate::analysis::test_grip_evidence) fn direct_delegate_container_macro_is_allowed(
    call_name: &str,
) -> bool {
    matches!(call_name, "vec")
}

pub(in crate::analysis::test_grip_evidence) fn direct_delegate_extra_call_is_inert(
    call_name: &str,
) -> bool {
    matches!(
        call_name,
        "clone"
            | "default"
            | "expect"
            | "extend"
            | "format"
            | "from"
            | "into"
            | "new"
            | "to_string"
            | "trim"
            | "unwrap"
            | "unwrap_or_default"
            | "Err"
            | "Ok"
            | "Some"
    )
}

pub(in crate::analysis::test_grip_evidence) fn direct_delegate_extra_call_is_allowed(
    candidate: &CallFact,
    owner_call: &CallFact,
) -> bool {
    direct_delegate_extra_call_is_inert(&candidate.name)
        || direct_delegate_parenthesized_macro_is_allowed(&candidate.name)
        || direct_delegate_container_macro_is_allowed(&candidate.name)
        || direct_delegate_post_owner_method_is_allowed(
            &candidate.name,
            &candidate.text,
            &owner_call.name,
        )
        || direct_delegate_std_identity_call_is_allowed(
            &candidate.name,
            &candidate.text,
            &owner_call.name,
        )
}

pub(in crate::analysis::test_grip_evidence) fn direct_delegate_post_owner_method_is_allowed(
    method_name: &str,
    text: &str,
    owner_name: &str,
) -> bool {
    if !matches!(method_name, "as_ref" | "cloned") {
        return false;
    }
    let cleaned = strip_comments_and_strings(text);
    cleaned.match_indices(owner_name).any(|(start, _)| {
        let before = cleaned[..start].chars().next_back();
        if before.is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_') {
            return false;
        }
        let after_name = &cleaned[start + owner_name.len()..];
        let after_name = after_name.trim_start();
        if !after_name.starts_with('(') {
            return false;
        }
        let Some(close_index) = matching_close_paren(after_name) else {
            return false;
        };
        after_name[close_index + 1..]
            .trim_start()
            .starts_with(&format!(".{method_name}("))
    })
}

pub(in crate::analysis::test_grip_evidence) fn direct_delegate_std_identity_call_is_allowed(
    call_name: &str,
    text: &str,
    owner_name: &str,
) -> bool {
    if call_name != "identity" {
        return false;
    }
    let cleaned = strip_comments_and_strings(text);
    cleaned.match_indices(owner_name).any(|(start, _)| {
        let before = cleaned[..start].trim_end();
        if !direct_delegate_std_identity_prefix_is_allowed(before) {
            return false;
        }
        let before_owner = cleaned[..start].chars().next_back();
        if before_owner.is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_') {
            return false;
        }
        cleaned[start + owner_name.len()..]
            .trim_start()
            .starts_with('(')
    })
}

pub(in crate::analysis::test_grip_evidence) fn matching_close_paren(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (idx, ch) in text.char_indices() {
        match ch {
            '(' => depth = depth.saturating_add(1),
            ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(idx);
                }
            }
            _ => {}
        }
    }
    None
}

pub(in crate::analysis::test_grip_evidence) fn helper_name_carries_owner_token(
    helper_name_lower: &str,
    owner_name: &str,
) -> bool {
    let owner_name_lower = owner_name.to_ascii_lowercase();
    if !owner_token_is_specific_enough(&owner_name_lower) {
        return false;
    }
    helper_name_lower
        .match_indices(&owner_name_lower)
        .any(|(start, _)| {
            let before = helper_name_lower[..start].chars().next_back();
            let after = helper_name_lower[start + owner_name_lower.len()..]
                .chars()
                .next();
            is_helper_token_boundary(before) && is_helper_token_boundary(after)
        })
}

pub(in crate::analysis::test_grip_evidence) fn owner_token_is_specific_enough(
    owner_name_lower: &str,
) -> bool {
    owner_name_lower.contains('_')
        || (owner_name_lower.len() >= 8
            && !matches!(
                owner_name_lower,
                "builder" | "convert" | "fixture" | "helper" | "parse" | "render"
            ))
}

pub(in crate::analysis::test_grip_evidence) fn is_helper_token_boundary(ch: Option<char>) -> bool {
    ch.is_none_or(|ch| ch == '_' || !ch.is_alphanumeric())
}

pub(in crate::analysis::test_grip_evidence) fn common_helper_owner_calls(
    helper_name: String,
    owner_sets: Vec<BTreeSet<String>>,
) -> Option<(String, BTreeSet<String>)> {
    let mut owner_sets = owner_sets.into_iter();
    let mut common = owner_sets.next()?;
    for owner_set in owner_sets {
        common = common.intersection(&owner_set).cloned().collect();
        if common.is_empty() {
            return None;
        }
    }
    Some((helper_name, common))
}

pub(in crate::analysis::test_grip_evidence) fn ambiguous_helper_owner_calls(
    helper_name: String,
    owner_sets: Vec<BTreeSet<String>>,
) -> Option<(String, BTreeSet<String>)> {
    if owner_sets.len() < 2 {
        return None;
    }
    let ambiguous = owner_sets.into_iter().flatten().collect::<BTreeSet<_>>();
    (!ambiguous.is_empty()).then_some((helper_name, ambiguous))
}

pub(in crate::analysis::test_grip_evidence) fn helper_owner_call_names_for_test(
    test: &TestSummary,
    call_names: &BTreeSet<String>,
    lookup: &HelperOwnerCallLookup<'_>,
    module_import_aliases: Option<&BTreeMap<String, ScopedModuleImportAlias>>,
    test_scoped_function_names: Option<&BTreeSet<String>>,
    production_owner_names: Option<&BTreeSet<String>>,
) -> BTreeSet<String> {
    let mut owner_names = helper_owner_call_names_from_qualified_calls(
        &test.calls,
        lookup.qualified_helper_modules,
        module_import_aliases,
    );
    let local_function_names = lookup.local_function_names_by_file.get(&test.file);
    owner_names.extend(helper_owner_call_names_from_direct_imported_helpers(
        &test.calls,
        lookup.direct_helper_import_aliases_by_file.get(&test.file),
        lookup.qualified_helpers,
        local_function_names,
    ));
    if let Some(file_helpers) = lookup.helpers.get(&test.file) {
        for call in test.calls.iter().filter(|call| {
            call_names.contains(&call.name)
                && same_file_unit_production_helper_call_is_allowed(
                    call,
                    test_scoped_function_names,
                    production_owner_names,
                )
        }) {
            if let Some(helper_owner_names) = file_helpers.get(&call.name) {
                owner_names.extend(helper_owner_names.iter().cloned());
            }
            if let Some(helper_owner_names) = lookup.unique_helpers.get(&call.name) {
                owner_names.extend(helper_owner_names.iter().cloned());
            }
        }
    } else {
        owner_names.extend(helper_owner_call_names_from_unique_helpers(
            call_names,
            lookup.unique_helpers,
        ));
    }
    owner_names.extend(helper_owner_call_names_from_production_helpers(
        test,
        call_names,
        lookup.production_helpers,
        local_function_names,
    ));
    owner_names
}

pub(in crate::analysis::test_grip_evidence) fn helper_owner_call_names_from_direct_imported_helpers(
    calls: &[CallFact],
    direct_helper_import_aliases: Option<&BTreeMap<String, ImportedFunctionAlias>>,
    qualified_helpers: &HelperOwnerCallsByModulePath,
    local_function_names: Option<&BTreeSet<String>>,
) -> BTreeSet<String> {
    let Some(direct_helper_import_aliases) = direct_helper_import_aliases else {
        return BTreeSet::new();
    };
    let mut owner_names = BTreeSet::new();
    for call in calls {
        if local_function_names.is_some_and(|names| names.contains(&call.name)) {
            continue;
        }
        let cleaned = strip_comments_and_strings(&call.text);
        if !call_text_contains_named_call(&cleaned, &call.name) {
            continue;
        }
        let Some(imported) = direct_helper_import_aliases.get(&call.name) else {
            continue;
        };
        let Some(helpers) = qualified_helpers.get(&imported.module_path) else {
            continue;
        };
        if let Some(helper_owner_names) = helpers.get(&imported.name) {
            owner_names.extend(helper_owner_names.iter().cloned());
        }
    }
    owner_names
}

#[cfg(test)]
thread_local! {
    static QUALIFIED_HELPER_CLEAN_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(in crate::analysis::test_grip_evidence) fn helper_owner_call_names_from_qualified_calls(
    calls: &[CallFact],
    qualified_helpers: &QualifiedHelperModules<'_>,
    module_import_aliases: Option<&BTreeMap<String, ScopedModuleImportAlias>>,
) -> BTreeSet<String> {
    let mut owner_names = BTreeSet::new();
    for call in calls {
        // The indexed name is required by every qualified and aliased match.
        // Check it before cleaning, but still clean candidate text before
        // testing its syntax: removing quoted text can change its spelling.
        if !qualified_helpers.by_name.contains_key(call.name.as_str()) {
            continue;
        }
        #[cfg(test)]
        QUALIFIED_HELPER_CLEAN_COUNT.with(|count| count.set(count.get() + 1));
        let cleaned = strip_comments_and_strings(&call.text);
        for &(module_path, helper_owner_names) in qualified_helpers.candidates(&cleaned, &call.name)
        {
            if code_contains_qualified_helper_call(&cleaned, module_path, &call.name)
                || code_contains_aliased_module_helper_call(
                    &cleaned,
                    module_path,
                    &call.name,
                    module_import_aliases,
                    call.line,
                )
            {
                owner_names.extend(helper_owner_names.iter().cloned());
            }
        }
    }
    owner_names
}

/// A module table inverted by helper name: for each helper name, the modules
/// that define it together with the owner names it reaches. A call can only
/// match a module whose table defines the call's own name, so the per-call
/// scan visits those modules instead of every module in the corpus (the
/// per-call full-corpus `get` dominated the MCP refresh's context build).
/// Built once per table and borrowed by every per-test lookup.
pub(in crate::analysis::test_grip_evidence) struct QualifiedHelperModules<'a> {
    by_name: BTreeMap<&'a str, Vec<(&'a str, &'a BTreeSet<String>)>>,
}

impl<'a> QualifiedHelperModules<'a> {
    pub(in crate::analysis::test_grip_evidence) fn new(
        modules: &'a HelperOwnerCallsByModulePath,
    ) -> Self {
        let mut by_name: BTreeMap<&'a str, Vec<(&'a str, &'a BTreeSet<String>)>> = BTreeMap::new();
        for (module_path, helpers) in modules {
            for (helper_name, owner_names) in helpers {
                by_name
                    .entry(helper_name.as_str())
                    .or_default()
                    .push((module_path.as_str(), owner_names));
            }
        }
        Self { by_name }
    }

    /// Every admitted qualified spelling contains `::` after lexical cleaning.
    /// An unqualified call therefore has no candidate module, regardless of
    /// corpus size. The candidates are exactly the modules that define
    /// `call_name`; the existing path/alias predicates stay authoritative.
    fn candidates(&self, cleaned: &str, call_name: &str) -> &[(&'a str, &'a BTreeSet<String>)] {
        if cleaned.contains("::") {
            self.by_name.get(call_name).map_or(&[], Vec::as_slice)
        } else {
            &[]
        }
    }
}

pub(in crate::analysis::test_grip_evidence) fn code_contains_aliased_module_helper_call(
    code: &str,
    module_path: &str,
    helper_name: &str,
    module_import_aliases: Option<&BTreeMap<String, ScopedModuleImportAlias>>,
    line: usize,
) -> bool {
    module_import_aliases.is_some_and(|aliases| {
        aliases.iter().any(|(alias, scoped)| {
            scoped.module_path_at(line) == Some(module_path)
                && code_contains_qualified_helper_call(code, alias, helper_name)
        })
    })
}

pub(in crate::analysis::test_grip_evidence) fn code_contains_qualified_helper_call(
    code: &str,
    module_path: &str,
    helper_name: &str,
) -> bool {
    // One search for the shared `module::helper(` tail; each hit is then
    // checked against the four admitted spellings (bare, `crate::`, `self::`,
    // `super::`) by the text just before it. This admits exactly the hits the
    // former per-prefix searches admitted, with one pattern allocation and
    // one searcher instead of four.
    let tail = format!("{module_path}::{helper_name}(");
    code.match_indices(&tail).any(|(tail_start, _)| {
        ["", "crate::", "self::", "super::"]
            .into_iter()
            .any(|prefix| {
                code[..tail_start]
                    .strip_suffix(prefix)
                    .is_some_and(|before| {
                        before
                            .chars()
                            .next_back()
                            .is_none_or(|ch| !is_rust_path_identifier_char(ch))
                    })
            })
    })
}

pub(in crate::analysis::test_grip_evidence) fn is_rust_path_identifier_char(ch: char) -> bool {
    ch == '_' || ch == ':' || ch.is_ascii_alphanumeric()
}

pub(in crate::analysis::test_grip_evidence) fn helper_owner_call_names_from_unique_helpers(
    call_names: &BTreeSet<String>,
    unique_helpers: &HelperOwnerCallsByName,
) -> BTreeSet<String> {
    call_names
        .iter()
        .filter_map(|helper_name| unique_helpers.get(helper_name))
        .flat_map(|owner_names| owner_names.iter().cloned())
        .collect()
}

pub(in crate::analysis::test_grip_evidence) fn helper_owner_call_names_from_production_helpers(
    test: &TestSummary,
    call_names: &BTreeSet<String>,
    production_helpers: &HelperOwnerCallsByPackage,
    local_function_names: Option<&BTreeSet<String>>,
) -> BTreeSet<String> {
    let Some(package) = package_scope(&test.file) else {
        return BTreeSet::new();
    };
    let Some(package_helpers) = production_helpers.get(&package) else {
        return BTreeSet::new();
    };
    call_names
        .iter()
        .filter(|helper_name| {
            !local_function_names.is_some_and(|names| names.contains(*helper_name))
        })
        .filter_map(|helper_name| package_helpers.get(helper_name))
        .flat_map(|owner_names| owner_names.iter().cloned())
        .collect()
}

pub(in crate::analysis::test_grip_evidence) fn ambiguous_owner_call_names_from_production_helpers(
    test: &TestSummary,
    production_helpers: &HelperOwnerCallsByPackage,
    local_function_names: Option<&BTreeSet<String>>,
) -> BTreeSet<String> {
    let Some(package) = package_scope(&test.file) else {
        return BTreeSet::new();
    };
    let Some(package_helpers) = production_helpers.get(&package) else {
        return BTreeSet::new();
    };
    test.calls
        .iter()
        .filter(|call| {
            !local_function_names.is_some_and(|names| names.contains(&call.name))
                && call_text_contains_unqualified_named_call(&call.text, &call.name)
        })
        .filter_map(|call| package_helpers.get(&call.name))
        .flat_map(|owner_names| owner_names.iter().cloned())
        .collect()
}

fn call_text_contains_unqualified_named_call(text: &str, name: &str) -> bool {
    text.match_indices(name).any(|(start, _)| {
        let before = text[..start].chars().next_back();
        if before
            .is_some_and(|ch| ch == ':' || ch == '.' || ch.is_ascii_alphanumeric() || ch == '_')
        {
            return false;
        }
        text[start + name.len()..].trim_start().starts_with('(')
    })
}

pub(in crate::analysis::test_grip_evidence) fn helper_owner_call_names_from_same_file_unit_production_helpers(
    test: &TestSummary,
    production_helpers: &HelperOwnerCallsByPackage,
    local_function_names: Option<&BTreeSet<String>>,
    test_scoped_function_names: Option<&BTreeSet<String>>,
    production_owner_names: Option<&BTreeSet<String>>,
) -> BTreeSet<String> {
    let Some(local_function_names) = local_function_names else {
        return BTreeSet::new();
    };
    let Some(package) = package_scope(&test.file) else {
        return BTreeSet::new();
    };
    let Some(package_helpers) = production_helpers.get(&package) else {
        return BTreeSet::new();
    };
    test.calls
        .iter()
        .filter(|call| local_function_names.contains(&call.name))
        .filter(|call| {
            same_file_unit_production_helper_call_is_allowed(
                call,
                test_scoped_function_names,
                production_owner_names,
            )
        })
        .filter_map(|call| package_helpers.get(&call.name))
        .flat_map(|owner_names| owner_names.iter().cloned())
        .collect()
}

pub(in crate::analysis::test_grip_evidence) fn same_file_unit_production_helper_call_is_allowed(
    call: &CallFact,
    test_scoped_function_names: Option<&BTreeSet<String>>,
    production_owner_names: Option<&BTreeSet<String>>,
) -> bool {
    let cleaned = strip_comments_and_strings(&call.text);
    if code_contains_parent_qualified_helper_call(&cleaned, &call.name) {
        return true;
    }
    !(test_scoped_function_names.is_some_and(|names| names.contains(&call.name))
        && production_owner_names.is_some_and(|names| names.contains(&call.name)))
        && call_text_contains_named_call(&cleaned, &call.name)
}

pub(in crate::analysis::test_grip_evidence) fn code_contains_parent_qualified_helper_call(
    code: &str,
    helper_name: &str,
) -> bool {
    let pattern = format!("super::{helper_name}(");
    code.match_indices(&pattern).any(|(start, _)| {
        code[..start]
            .chars()
            .next_back()
            .is_none_or(|before| !is_rust_path_identifier_char(before))
    })
}

// `RelationReason` and `RelationConfidence` now live in `crate::domain::evidence`.
// They are re-exported at the top of this file so callers can still import them
// from here without source-level changes.

#[cfg(test)]
mod tests;

/// Exact-file key for a file with no module stem. Non-UTF-8 paths fail
/// closed, like `module_stem` (#3545).
pub(in crate::analysis::test_grip_evidence) fn crate_root_file_key(path: &Path) -> Option<String> {
    let text = path.to_str()?.replace('\\', "/");
    let text = text.trim_start_matches("./");
    (!text.is_empty()).then(|| text.to_string())
}

/// Run-scoped answers to the bounded helper walk's three source questions
/// (#9575). Each answer depends only on index-resident facts: whether a
/// helper is declared `async`, whether a caller's executable syntax resolves
/// a call to a helper, and whether a helper's body resolves a call to an
/// owner. The walk asks them again for every test that shares a helper and
/// for every owner that shares a test, so each is read from source once per
/// key: per helper, per (caller, helper), and per (helper, owner).
///
/// Keys are addresses of index-resident tests and functions, valid for the
/// index borrow the owning context holds; the owner is keyed by its symbol id.
/// The first two tables are bounded by the calls the index holds and stay for
/// the run. The owner table grows with the owners asked, so it is dropped at
/// each window boundary with the per-(test, owner) answers it serves.
#[derive(Default)]
pub(in crate::analysis::test_grip_evidence) struct HelperWalkMemo {
    declared_async: Mutex<std::collections::HashMap<usize, Option<bool>>>,
    entry_resolves: Mutex<std::collections::HashMap<(HelperWalkCaller, usize), bool>>,
    body_calls_owner: Mutex<std::collections::HashMap<usize, BTreeMap<String, bool>>>,
}

/// Who is calling at one hop of the helper walk: the indexed test itself, or
/// the call view of an indexed helper reached from it.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::analysis::test_grip_evidence) enum HelperWalkCaller {
    Test(usize),
    Helper(usize),
}

impl HelperWalkCaller {
    pub(in crate::analysis::test_grip_evidence) fn test(test: &TestSummary) -> Self {
        Self::Test(std::ptr::from_ref(test) as usize)
    }
}

impl HelperWalkMemo {
    fn clear_owner_answers(&self) {
        memo(&self.body_calls_owner).clear();
    }

    fn declared_async(&self, helper: &FunctionSummary, index: &RustIndex) -> Option<bool> {
        let key = std::ptr::from_ref(helper) as usize;
        if let Some(answer) = memo(&self.declared_async).get(&key) {
            return *answer;
        }
        #[cfg(test)]
        HELPER_WALK_SOURCE_READS.with(|count| count.set(count.get() + 1));
        let answer = crate::analysis::classify::function_declaration_is_async(helper, index);
        memo(&self.declared_async).insert(key, answer);
        answer
    }

    fn entry_resolves(
        &self,
        caller_key: HelperWalkCaller,
        caller: &TestSummary,
        helper: &FunctionSummary,
        index: &RustIndex,
    ) -> bool {
        let key = (caller_key, std::ptr::from_ref(helper) as usize);
        if let Some(answer) = memo(&self.entry_resolves).get(&key) {
            return *answer;
        }
        #[cfg(test)]
        HELPER_WALK_SOURCE_READS.with(|count| count.set(count.get() + 1));
        let answer = if requires_inherent_receiver_identity(helper) {
            inherent_owner_call_resolves(caller, helper, index)
        } else {
            free_helper_call_resolves(caller, helper, index)
        };
        memo(&self.entry_resolves).insert(key, answer);
        answer
    }

    fn body_calls_owner(
        &self,
        helper: &FunctionSummary,
        body: &TestSummary,
        owner: &FunctionSummary,
        index: &RustIndex,
    ) -> bool {
        let key = std::ptr::from_ref(helper) as usize;
        if let Some(answer) = memo(&self.body_calls_owner)
            .get(&key)
            .and_then(|owners| owners.get(owner.id.0.as_str()))
        {
            return *answer;
        }
        #[cfg(test)]
        HELPER_WALK_SOURCE_READS.with(|count| count.set(count.get() + 1));
        let answer = inherent_owner_call_resolves(body, owner, index);
        memo(&self.body_calls_owner)
            .entry(key)
            .or_default()
            .insert(owner.id.0.clone(), answer);
        answer
    }
}

#[cfg(test)]
thread_local! {
    /// Source questions the helper walk answered by reading syntax on this
    /// thread, rather than from its run memo.
    pub(in crate::analysis::test_grip_evidence) static HELPER_WALK_SOURCE_READS:
        std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
thread_local! {
    /// Helper bodies the walk descended into on this thread, at any hop.
    pub(in crate::analysis::test_grip_evidence) static HELPER_WALK_BODY_VISITS:
        std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The caller-independent part of the walk's entry check. A helper that needs
/// no inherent receiver identity is resolved as a free call, and
/// `free_helper_call_resolves` refuses every helper that is not a free
/// function, whoever calls it. Such a helper (an associated function without
/// `self`, a trait method) can be refused before its body is walked.
fn helper_entry_can_resolve(helper: &FunctionSummary) -> bool {
    requires_inherent_receiver_identity(helper)
        || helper.item.container == crate::analysis::facts::FunctionContainer::Free
}

/// The walk with no answers carried between calls; see
/// [`inherent_helper_path_reaches_owner_with_memo`].
#[cfg(test)]
pub(in crate::analysis::test_grip_evidence) fn inherent_helper_path_reaches_owner(
    caller: &TestSummary,
    owner: &FunctionSummary,
    index: &RustIndex,
    remaining: usize,
    visited: &mut BTreeSet<(PathBuf, usize, String)>,
) -> bool {
    inherent_helper_path_reaches_owner_with_memo(
        HelperWalkCaller::test(caller),
        caller,
        owner,
        index,
        remaining,
        visited,
        &HelperWalkMemo::default(),
    )
}

pub(in crate::analysis::test_grip_evidence) fn inherent_helper_path_reaches_owner_with_memo(
    caller_key: HelperWalkCaller,
    caller: &TestSummary,
    owner: &FunctionSummary,
    index: &RustIndex,
    remaining: usize,
    visited: &mut BTreeSet<(PathBuf, usize, String)>,
    walk_memo: &HelperWalkMemo,
) -> bool {
    if remaining == 0 {
        return false;
    }
    let Some(facts) = index.files().get(&caller.file) else {
        return false;
    };
    for helper in facts.functions.iter().filter(|helper| {
        caller.calls.iter().any(|call| call.name == helper.name)
            && !facts.tests.iter().any(|test| {
                test.file == helper.file
                    && test.start_line == helper.start_line
                    && test.name == helper.name
            })
    }) {
        if visited.contains(&(helper.file.clone(), helper.start_line, helper.name.clone())) {
            continue;
        }
        // No caller's call to this helper can resolve (see
        // `helper_entry_can_resolve`), so its body is never walked: a file of
        // associated constructors that name one another would otherwise be
        // explored at every hop only to be refused at the entry check below.
        if !helper_entry_can_resolve(helper) {
            continue;
        }
        // A resolved async call constructs a future; this bounded traversal
        // does not establish polling. Refuse its body at every helper hop,
        // while keeping synchronous helpers with dormant async blocks eligible.
        if walk_memo.declared_async(helper, index) != Some(false) {
            continue;
        }
        #[cfg(test)]
        HELPER_WALK_BODY_VISITS.with(|count| count.set(count.get() + 1));
        visited.insert((helper.file.clone(), helper.start_line, helper.name.clone()));
        // A call view of the helper, not an assertion or test-evidence claim.
        let body = TestSummary {
            name: helper.name.clone(),
            file: helper.file.clone(),
            start_line: helper.start_line,
            end_line: helper.end_line,
            body: helper.body.clone(),
            calls: helper.calls.clone(),
            assertions: Vec::new(),
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            attrs: helper.attrs.clone(),
            nested_fn_names: helper.nested_fn_names.clone(),
            let_bindings: helper.let_bindings.clone(),
            generated: None,
        };
        // Whether this helper leads to the owner is asked before whether the
        // caller's own syntax resolves the call to it. Both must hold and
        // neither changes the other, so the order cannot change the answer;
        // the first is shared by every test that names the helper, while the
        // second is a fresh syntax read per caller, now made only for a
        // helper that can reach the owner.
        let leads_to_owner = walk_memo.body_calls_owner(helper, &body, owner, index)
            || inherent_helper_path_reaches_owner_with_memo(
                HelperWalkCaller::Helper(std::ptr::from_ref(helper) as usize),
                &body,
                owner,
                index,
                remaining - 1,
                visited,
                walk_memo,
            );
        visited.remove(&(helper.file.clone(), helper.start_line, helper.name.clone()));
        if leads_to_owner && walk_memo.entry_resolves(caller_key, caller, helper, index) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod type_parameter_qualified_call_tests;
