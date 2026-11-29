//! Which same-named free function a test's call names (#6292, #6537,
//! #6544).
//!
//! A call matched by its last path segment alone lets a test of `b::render`
//! relate to, reach, and lend tokens or pins to a changed `a::render`. This
//! module is the one rule diff-mode related tests, repo-mode test grip and
//! the owner-return pin share to tell those definitions apart.
//!
//! The rule only applies when the owner is a module-level `fn` and another
//! module-level `fn` of the same name exists in the owner's crate. For
//! each call of the name in the test body it reads the spelled path:
//!
//! - a qualified call's leading `crate`, `self` or `super` resolves from
//!   the test's module; any other leading segment must be bound by a `use`
//!   around the test (followed through its path, renames included), a `mod`
//!   declared there, or one of the owner's own crate names as seen from the
//!   test's crate. A dependency's `other_dep::a::render(..)` stays unsettled;
//! - a bare call is bound by the innermost scope that binds the name: a `use`
//!   at the test body's top level, then each enclosing module's own `use`
//!   items and item definitions, following `use super::*` outward and
//!   reading other globs. A binding inside a nested block of the test leaves
//!   every call of that name unsettled. A `const`, `static` or tuple
//!   `struct` of the name in one of those scopes is what the bare call runs,
//!   so the call settles away from every definition (#14087).
//!
//! A call settles on the owner only when the spelled path matches the
//! owner and nothing else. It settles on another definition only when it
//! matches that definition and not the owner. Everything else (a renamed
//! bare import, an unparseable file, a re-export path, a definition the
//! parser could not place) stays unsettled, and callers keep their prior
//! behavior: an unsettled call never grants new credit.
//!
//! A test that may reach the owner without a spelled call of its name (the
//! owner passed as a value, `.map(crate::a::render)`, or called through a
//! renaming import, `use crate::a::render as fast;`) never settles on
//! another definition: it stays unsettled. A test in another package, or a
//! module that matches no placed definition, is unsettled the same way.
//!
//! [`OwnerCallIdentity::resolve_test`] aggregates a test's calls for coarse
//! related-test selection; the owner-return pin resolves its asserted call
//! alone with [`OwnerCallIdentity::resolve_call`].
//!
//! This is bounded syntax, not name resolution. File-backed module paths
//! come from the file's location under `src/`; a package with any `#[path]`
//! attribute switches the rule off. In a package with both `src/lib.rs` and
//! `src/main.rs`, a `src/` module belongs to the root whose top-level `mod`
//! declarations name it; one neither or both roots name switches the rule
//! off for its definitions and leaves its tests outside the owner's crate. Macro-generated items are a documented
//! residual that reads unsettled or mismatched, never as a new grant.

use super::super::rust_index::{FunctionSummary, RustIndex, TestSummary};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::{FunctionContainer, FunctionImplContext};
use crate::analysis::syntax::{
    NameScope, NameScopes, RustModuleTreeEdge, UseBinding, rust_module_tree_scan,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// What a test's calls of the owner's name settle on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::analysis) enum CallTarget {
    /// At least one call names the owner and nothing else.
    Owner,
    /// Every call names another definition, never the owner.
    Other,
    /// No call settles the question.
    Unsettled,
}

// A line can contain several differently named caller functions.
type TestKey = (PathBuf, usize, String);

/// One identity per owner and purpose per run, built on first ask. Keyed by
/// the identity purpose and owner's parser symbol id, which is unique per definition even when
/// two same-named owners share one source line (inline sibling modules).
type SharedOwnerScopes = BTreeMap<PathBuf, (Arc<str>, Option<Arc<super::owner_pin::FileScopes>>)>;

type SharedIdentities = BTreeMap<(bool, String), Option<std::sync::Arc<OwnerCallIdentity>>>;
type SoloIdentities = BTreeMap<String, Option<std::sync::Arc<OwnerCallIdentity>>>;
type DeriveBindingSites = Arc<Vec<(String, Option<(usize, usize)>)>>;
type DeriveBindingMemo = BTreeMap<(Arc<str>, Vec<String>), DeriveBindingSites>;

/// Memo key for the local-rival answer: owner id, test file, name and start
/// line, and a hash of the test body.
type LocalRivalKey = (String, std::path::PathBuf, String, usize, u64);

/// Memo key for the item bindings of one test body read for one owner: the
/// owner's id, the test's file, start line and name, and a hash of the body.
pub(super) type ItemBindingsKey = (String, std::path::PathBuf, usize, String, u64);

mod rename_spellings;

/// `(bare name, enum name, test file)`.
type EnumVariantValueKey = (String, String, std::path::PathBuf);

/// Per-index memos for the call-identity family (#7716 residual).
///
/// Every producer that classifies probes rebuilds its [`RustIndex`] per
/// analysis run (the CLI diff pass, an MCP refresh, an LSP analysis), so a
/// memo held here lives exactly one run and can never outlive the sources it
/// was computed from. A cloned index starts with empty memos and recomputes
/// them on demand. Without the memo each construction repeated a whole-index
/// layout scan and each probe re-parsed every candidate test: measured
/// ~28 ms of related-test work per probe pair on a 20-package corpus where
/// the work is identical across probes.
#[derive(Default)]
pub(crate) struct CallIdentityMemos {
    /// One workspace shape pass per index, shared by every
    /// [`OwnerCallIdentity`] construction and the `#[path]` remap check.
    shapes: std::sync::OnceLock<BTreeMap<Option<String>, std::sync::Arc<PackageCallIdentityShape>>>,
    /// One identity per owner definition per run. Its per-test memo and
    /// scope parses then serve every probe and every pin of the run instead
    /// of dying with each construction.
    identities: Mutex<SharedIdentities>,
    /// Lexical source facts shared by all short-lived owner-pin syntax contexts.
    pub(super) owner_file_scopes: Mutex<SharedOwnerScopes>,
    /// One syntax owner for every inherent-receiver query of the run, so the
    /// workspace trusted-macro scan behind assertion admission is paid once
    /// per index rather than once per (seam, test) receiver check.
    ///
    /// Held directly, not behind a lock: its memos are already `SyncMemo`s, and
    /// a guard held across a query would serialize every worker and could
    /// re-enter on the rayon thread that steals a sibling seam mid-scan.
    pub(super) receiver_pin_syntax: super::OwnerPinSyntax,
    /// #11509: the whole-workspace macro-site scan, parsed once per index and
    /// absorbed by every owner-pin syntax instance over it (the diff pass's
    /// candidate index, the seam walk, the receiver owner above, the seam
    /// inventory). Keyed by the index state it was computed under.
    pub(super) macro_site_scans: super::owner_pin::SharedMacroScans,
    /// #13754: every `matches` binding site in the workspace, for the
    /// `assert!(matches!(..))` argument check. Parsed once per index, not once
    /// per owner-pin syntax instance, so the diff pass, the seam walk and
    /// every other instance over this index share one corpus scan.
    pub(super) matches_binding_sites: std::sync::OnceLock<
        Vec<(
            std::path::PathBuf,
            crate::analysis::syntax::MacroBindingSite,
        )>,
    >,
    /// #9218: the same per owner, built even when the owner has no
    /// same-named rival, for resolving a qualified call's spelled path.
    solo_identities: Mutex<SoloIdentities>,
    /// RIPR-SPEC-0035: every workspace `const`/`static` by name with its
    /// file and masked initializer, built once per index on first use by
    /// the owner-return pin's self-computed expected-value check.
    constants: std::sync::OnceLock<ConstantTable>,
    /// #9209: the workspace's non-plain `Drop` impls, read once per index so
    /// `drop_is_plain` is a lookup instead of a per-probe corpus parse.
    drop_impls: std::sync::OnceLock<super::element_field_pin::DropImplIndex>,
    /// #9638: how many `struct`/`enum`/`union`/`type` items of each name the
    /// workspace declares, read once per index so a receiver-type check is a
    /// lookup instead of a masked scan of every indexed file.
    type_name_counts: std::sync::OnceLock<BTreeMap<String, usize>>,
    /// #10701: every indexed source with comments and strings masked, built
    /// once per index for the repair-start Drop-type gate.
    masked_sources: std::sync::OnceLock<Vec<String>>,
    /// #11870: how many times each identifier appears in the raw text of every
    /// indexed source, a `fn <name>` definition not counted. Built once per
    /// index for the weak-read start's "no other mention of the owner" gate.
    identifier_mentions: std::sync::OnceLock<BTreeMap<String, usize>>,
    /// #10701: per type name, whether a `type` alias declares it and which
    /// further type names its renames and definitions mention, so each name is
    /// read from the corpus once per run instead of once per seam.
    type_word_facts: Mutex<BTreeMap<String, (bool, Vec<String>)>>,
    /// #10625: derive, blanket-impl and macro sources the index cannot list,
    /// read once per index for the sole-method credit.
    hidden_impls: std::sync::OnceLock<super::implicit_call::HiddenImpls>,
    /// #10977: whole-index macro-rebound answers keyed by requested name
    /// set, so the fixed-set production callers share one parser-backed
    /// scan per set instead of rescanning the corpus per probe.
    macro_rebound: crate::analysis::sync_memo::SyncMemo<BTreeMap<Vec<String>, bool>>,
    /// #10977: how many unmemoized rebound scans ran on this index.
    /// Test-only scaling probe: repeated probes must not rescan.
    #[cfg(test)]
    rebound_scans: std::sync::atomic::AtomicUsize,
    /// #16277: whether any indexed file exports a macro under a std macro's
    /// name, read once per index rather than once per renamed-call query.
    std_macro_export: std::sync::OnceLock<bool>,
    /// #16277: how many workspace `macro_export` inventory scans ran on this
    /// index. Test-only: repeated queries must reuse the first scan.
    #[cfg(test)]
    std_macro_export_scans: std::sync::atomic::AtomicUsize,
    /// #8917: whether a type name carries a unique workspace `Default` derive.
    pub(in crate::analysis) type_derives_default: Mutex<BTreeMap<String, bool>>,
    /// Exact-source, requested-name binding scans used by the closed assertion
    /// value check. Different source bytes or trusted names never share a result;
    /// the whole memo expires with this analysis index, including on clone.
    pub(super) standard_derive_bindings: Mutex<DeriveBindingMemo>,
    /// #13525: per (test file, type name), whether the file imports that name
    /// from a crate outside the workspace. The answer depends on the file's
    /// syntax alone, so the per-(probe, test) receiver check reads it once.
    external_imports: Mutex<BTreeMap<(std::path::PathBuf, String), bool>>,
    /// Per (owner file, owner module, owner name, test directory, whether
    /// the test file is an integration-test root): the re-exports of the
    /// owner through other members' roots (#15911). The answer reads
    /// manifests and one root file per member, none of which depend on the
    /// test beyond its package and that class.
    member_reexports: Mutex<BTreeMap<MemberReexportKey, Arc<MemberReexports>>>,
    /// Per (owner, test, source), the item bindings read from the test body
    /// (#13868). The tree walk depends on the body text, the owner name and
    /// the owner's call identity against that test, never on the seam or
    /// the assertion, so the per-(seam, related test, assertion) shadow check
    /// reads it once instead of re-walking a large test file each time.
    item_bindings:
        Mutex<BTreeMap<ItemBindingsKey, std::sync::Arc<super::indirect_owner::ItemBindings>>>,
    /// Per (owner, test), whether the test calls the owner's name only through a
    /// module of its own file that defines a rival (#13868). The answer scans
    /// every indexed function and lexes the test file, and depends on the
    /// index, owner and test alone, so the per-(seam, related test) check
    /// pays it once.
    local_rival_modules: Mutex<BTreeMap<LocalRivalKey, bool>>,
    /// Per (trait name, receiver head), whether some indexed source may
    /// implement the trait for a std-headed type. The answer reads every
    /// indexed file's syntax and depends on the index alone, so the
    /// per-related-test receiver check pays one workspace pass per pair
    /// instead of one per test (and does not cycle the bounded file-snapshot
    /// memo once per test).
    std_impl_sources: Mutex<BTreeMap<(String, String), bool>>,
    /// Per type name, the one indexed file that declares it (`None` when no
    /// file or several files do). The answer depends only on the indexed
    /// sources, so the per-(seam, test) enum-variant check reads it once
    /// instead of masking every file that mentions the name each time.
    sole_type_declarers: Mutex<BTreeMap<String, Option<std::path::PathBuf>>>,
    /// Whether a bare name in one test file is an imported unit variant of
    /// one enum (#12940). The receiver check asks this for every bare
    /// receiver of every (owner, test) pair, and each answer parses the
    /// declaring file and walks it for the enum. It depends only on the
    /// indexed sources and the three names.
    enum_variant_values: Mutex<BTreeMap<EnumVariantValueKey, bool>>,
    /// Positions in [`RustIndex::functions`] order of every function, keyed by
    /// its name without a `r#` prefix, built once per index so a per-(seam,
    /// test) free-function lookup reads one bucket instead of every function.
    functions_by_unraw_name: std::sync::OnceLock<std::collections::HashMap<String, Vec<usize>>>,
    /// #12886: the cross-file resolver for assertion-forwarding workspace
    /// macros, built on first use by a gap that needs it.
    assertion_wrapper_visibility:
        std::sync::OnceLock<crate::analysis::facts::macro_visibility::MacroVisibility>,
    /// #15277: whether no workspace source may answer `.into()` another way
    /// and the workspace is closed, read once per index by the `.into()`
    /// through `From` reading.
    into_workspace_clear: std::sync::OnceLock<bool>,
    /// #15277: per `From` owner id, the file-level refusals of the `.into()`
    /// reading, which depend on the owner and the indexed sources alone.
    into_owner_clear: Mutex<BTreeMap<String, bool>>,
    /// #11738: per test file, the text prefilters of the bare-call binding
    /// checks, read once per file source instead of once per (owner, test).
    file_spellings: rename_spellings::FileSpellingsMemo,
}

impl CallIdentityMemos {
    /// The memoized bare-call prefilter spellings of `file`, read from its
    /// indexed `source`.
    fn file_spellings(
        &self,
        file: &std::path::Path,
        source: &std::sync::Arc<str>,
    ) -> std::sync::Arc<rename_spellings::FileSpellings> {
        rename_spellings::file_spellings(&self.file_spellings, file, source)
    }

    /// The memoized item bindings for `key`, computed by `compute` on first
    /// use (recomputed, not cached, if the lock is poisoned).
    pub(super) fn item_bindings(
        &self,
        key: ItemBindingsKey,
        compute: impl FnOnce() -> super::indirect_owner::ItemBindings,
    ) -> std::sync::Arc<super::indirect_owner::ItemBindings> {
        if let Ok(cache) = self.item_bindings.lock()
            && let Some(found) = cache.get(&key)
        {
            return std::sync::Arc::clone(found);
        }
        let bindings = std::sync::Arc::new(compute());
        if let Ok(mut cache) = self.item_bindings.lock() {
            cache.insert(key, std::sync::Arc::clone(&bindings));
        }
        bindings
    }

    /// The memoized local-rival answer for `key`, computed by `compute` on
    /// first use (recomputed, not cached, if the lock is poisoned).
    fn local_rival_module(&self, key: LocalRivalKey, compute: impl FnOnce() -> bool) -> bool {
        if let Ok(cache) = self.local_rival_modules.lock()
            && let Some(found) = cache.get(&key)
        {
            return *found;
        }
        let answer = compute();
        if let Ok(mut cache) = self.local_rival_modules.lock() {
            cache.insert(key, answer);
        }
        answer
    }

    /// The memoized answer for (`file`, `name`), computed by `compute` on
    /// first use (recomputed, not cached, if the lock is poisoned).
    pub(super) fn external_import(
        &self,
        file: &std::path::Path,
        name: &str,
        compute: impl FnOnce() -> bool,
    ) -> bool {
        let key = (file.to_path_buf(), name.to_string());
        if let Ok(cache) = self.external_imports.lock()
            && let Some(found) = cache.get(&key)
        {
            return *found;
        }
        let answer = compute();
        if let Ok(mut cache) = self.external_imports.lock() {
            cache.insert(key, answer);
        }
        answer
    }

    /// Positions (in [`RustIndex::functions`] order) of the functions whose
    /// name, `r#` prefix removed, is `unraw_name`; ascending.
    pub(super) fn function_positions_named<'m>(
        &'m self,
        index: &RustIndex,
        unraw_name: &str,
    ) -> &'m [usize] {
        self.functions_by_unraw_name
            .get_or_init(|| {
                let mut by_name: std::collections::HashMap<String, Vec<usize>> =
                    std::collections::HashMap::new();
                for (position, function) in index.functions().iter().enumerate() {
                    let name = function.name.strip_prefix("r#").unwrap_or(&function.name);
                    by_name.entry(name.to_string()).or_default().push(position);
                }
                by_name
            })
            .get(unraw_name)
            .map_or(&[], Vec::as_slice)
    }

    /// The memoized std-impl source answer for (`trait_name`, `head`),
    /// computed by `compute` on first use (recomputed, not cached, if the
    /// lock is poisoned).
    pub(in crate::analysis) fn std_impl_source(
        &self,
        trait_name: &str,
        head: &str,
        compute: impl FnOnce() -> bool,
    ) -> bool {
        let key = (trait_name.to_string(), head.to_string());
        if let Ok(cache) = self.std_impl_sources.lock()
            && let Some(found) = cache.get(&key)
        {
            return *found;
        }
        let answer = compute();
        if let Ok(mut cache) = self.std_impl_sources.lock() {
            cache.insert(key, answer);
        }
        answer
    }

    /// The memoized sole declaring file for `name`, computed by `compute` on
    /// first use (recomputed, not cached, if the lock is poisoned).
    pub(super) fn sole_type_declarer(
        &self,
        name: &str,
        compute: impl FnOnce() -> Option<std::path::PathBuf>,
    ) -> Option<std::path::PathBuf> {
        if let Ok(cache) = self.sole_type_declarers.lock()
            && let Some(found) = cache.get(name)
        {
            return found.clone();
        }
        let answer = compute();
        if let Ok(mut cache) = self.sole_type_declarers.lock() {
            cache.insert(name.to_string(), answer.clone());
        }
        answer
    }

    /// The memoized answer for one `(name, enum, test file)` variant query,
    /// computed by `compute` on first use (recomputed, not cached, if the
    /// lock is poisoned).
    pub(super) fn enum_variant_value(
        &self,
        name: &str,
        enum_name: &str,
        test_file: &std::path::Path,
        compute: impl FnOnce() -> bool,
    ) -> bool {
        let key = (
            name.to_string(),
            enum_name.to_string(),
            test_file.to_path_buf(),
        );
        if let Ok(cache) = self.enum_variant_values.lock()
            && let Some(found) = cache.get(&key)
        {
            return *found;
        }
        let answer = compute();
        if let Ok(mut cache) = self.enum_variant_values.lock() {
            cache.insert(key, answer);
        }
        answer
    }

    /// The memoized assertion-wrapper resolver, built by `build` on first use.
    pub(super) fn assertion_wrapper_visibility(
        &self,
        build: impl FnOnce() -> crate::analysis::facts::macro_visibility::MacroVisibility,
    ) -> &crate::analysis::facts::macro_visibility::MacroVisibility {
        self.assertion_wrapper_visibility.get_or_init(build)
    }

    pub(super) fn hidden_impls(&self, index: &RustIndex) -> &super::implicit_call::HiddenImpls {
        self.hidden_impls
            .get_or_init(|| super::implicit_call::HiddenImpls::build(index))
    }

    /// How many full-workspace macro scans the run-shared receiver syntax
    /// owner has paid.
    #[cfg(test)]
    pub(in crate::analysis) fn receiver_scan_passes(&self) -> u32 {
        self.receiver_pin_syntax.workspace_scan_passes()
    }

    /// The memoized identifier mention counts, built by `build` on first use.
    pub(in crate::analysis) fn identifier_mentions(
        &self,
        build: impl FnOnce() -> BTreeMap<String, usize>,
    ) -> &BTreeMap<String, usize> {
        self.identifier_mentions.get_or_init(build)
    }

    /// The memoized masked sources, built by `build` on first use.
    pub(in crate::analysis) fn masked_sources(
        &self,
        build: impl FnOnce() -> Vec<String>,
    ) -> &[String] {
        self.masked_sources.get_or_init(build)
    }

    /// The memoized facts for type name `word`, computed by `compute` on
    /// first use (recomputed, not cached, if the lock is poisoned).
    pub(in crate::analysis) fn type_word_facts(
        &self,
        word: &str,
        compute: impl FnOnce() -> (bool, Vec<String>),
    ) -> (bool, Vec<String>) {
        if let Ok(cache) = self.type_word_facts.lock()
            && let Some(found) = cache.get(word)
        {
            return found.clone();
        }
        let computed = compute();
        if let Ok(mut cache) = self.type_word_facts.lock() {
            cache.insert(word.to_string(), computed.clone());
        }
        computed
    }

    /// The memoized type-name declaration counts, built by `build` on first use.
    pub(super) fn type_name_counts(
        &self,
        build: impl FnOnce() -> BTreeMap<String, usize>,
    ) -> &BTreeMap<String, usize> {
        self.type_name_counts.get_or_init(build)
    }

    /// The memoized rebound answer for requested macro set `key`
    /// (sorted), computed by `compute` outside the lock on first use.
    /// The scan is a pure function of the index sources, which never
    /// change after the build except through producers that
    /// [`clear`](Self::clear) these memos. Two workers that miss together
    /// may each scan; the first insert wins and both get the same answer.
    pub(in crate::analysis) fn macro_rebound(
        &self,
        key: Vec<String>,
        compute: impl FnOnce() -> bool,
    ) -> bool {
        if let Some(found) = self.macro_rebound.borrow().get(&key) {
            return *found;
        }
        let computed = compute();
        #[cfg(test)]
        self.rebound_scans
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        *self
            .macro_rebound
            .borrow_mut()
            .entry(key)
            .or_insert(computed)
    }

    /// How many unmemoized rebound scans ran on this index (#10977
    /// scaling probe). Every repeated probe of one analysis must reuse
    /// the first scan, so a repeated fixed-set query keeps this at one.
    #[cfg(test)]
    pub(in crate::analysis) fn rebound_scan_count(&self) -> usize {
        self.rebound_scans
            .load(std::sync::atomic::Ordering::Relaxed)
    }
}

impl Clone for CallIdentityMemos {
    fn clone(&self) -> Self {
        // A cloned index recomputes: the memos describe THIS index's sources,
        // and a clone may be mutated independently of the original.
        Self::default()
    }
}

impl std::fmt::Debug for CallIdentityMemos {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CallIdentityMemos")
            .finish_non_exhaustive()
    }
}

/// The whole-index answers one package's call-identity checks need: whether
/// any of its files carries a `#[path]` attribute (which switches the rule
/// off) and how the package splits `src/` between its crates.
struct PackageCallIdentityShape {
    remaps_module_paths: bool,
    /// A `tests/` file remaps only modules of its own directory
    /// ([`path_attributes_stay_in_test_dir`]): that moves no module of an
    /// owner outside `tests/`, so only owners under `tests/` turn the rule off.
    remaps_test_modules: bool,
    /// A file of the package invokes `include!`, which can compile another
    /// file's items (a `tests/` file into the library, a `src/` file into an
    /// integration test) into a crate its location does not show.
    includes_source: bool,
    /// A `#[path]` of the package may name a file outside the directory of
    /// the file that declares it ([`path_literals_stay_below`]), so it can
    /// mount a `tests/` file into the library or a `src/` file into an
    /// integration test.
    mounts_outside_directory: bool,
    layout: CrateLayout,
}

/// One workspace pass over `index.files()`, grouping the `#[path]` remap
/// flag and the crate-root sources by package key. Mirrors the per-package
/// scans it replaces exactly: `has_path_attribute` over every file of the
/// package (`package_remaps_module_paths`), and the `lib.rs`/`main.rs`
/// root-source collection of [`CrateLayout::new`] with the same
/// `under_tests_dir` and `src_body` filters.
fn scan_call_identity_shapes(
    index: &RustIndex,
) -> BTreeMap<Option<String>, std::sync::Arc<PackageCallIdentityShape>> {
    // Per package: (a `#[path]` that may move any module, a `#[path]` that
    // only rearranges an integration-test crate).
    let mut remaps: BTreeMap<Option<String>, (bool, bool)> = BTreeMap::new();
    let mut includes: BTreeSet<Option<String>> = BTreeSet::new();
    let mut mounts: BTreeSet<Option<String>> = BTreeSet::new();
    let mut libs: BTreeMap<Option<String>, Vec<std::sync::Arc<str>>> = BTreeMap::new();
    let mut mains: BTreeMap<Option<String>, Vec<std::sync::Arc<str>>> = BTreeMap::new();
    for (path, facts) in index.files().iter() {
        let package = package_key_in(index, path);
        remaps.entry(package.clone()).or_insert((false, false));
        if source_includes_a_file(&facts.data().source) {
            includes.insert(package.clone());
        }
        if has_path_attribute(&facts.data().source)
            && !path_literals_stay_below(&facts.data().source)
        {
            mounts.insert(package.clone());
        }
        if has_path_attribute(&facts.data().source)
            && !path_attributes_only_select_cfg_alternatives(&facts.data().source)
        {
            // A `tests/` file whose remaps stay in its own directory can only
            // rearrange that integration-test crate (#12771).
            let in_tests =
                under_tests_dir(path) && path_attributes_stay_in_test_dir(&facts.data().source);
            let flags = remaps.entry(package.clone()).or_insert((false, false));
            if in_tests {
                flags.1 = true;
            } else {
                flags.0 = true;
            }
        }
        if under_tests_dir(path) {
            continue;
        }
        match src_body(&super::related_tests::normalize_path(path)) {
            Some("lib.rs") => libs
                .entry(package)
                .or_default()
                .push(std::sync::Arc::clone(&facts.data().source)),
            Some("main.rs") => mains
                .entry(package)
                .or_default()
                .push(std::sync::Arc::clone(&facts.data().source)),
            _ => {}
        }
    }
    // Every file's package key is inserted into `remaps` above, so it
    // already holds every package with an indexed file.
    remaps
        .into_iter()
        .map(|(package, (remaps_module_paths, remaps_test_modules))| {
            let lib = libs.get(&package).cloned().unwrap_or_default();
            let main = mains.get(&package).cloned().unwrap_or_default();
            let declared = |sources: Vec<std::sync::Arc<str>>| match sources.as_slice() {
                [source] => declared_first_segments(source),
                _ => None,
            };
            let main_only = lib.is_empty() && !main.is_empty();
            let roots =
                (!lib.is_empty() && !main.is_empty()).then(|| (declared(lib), declared(main)));
            let shape = PackageCallIdentityShape {
                remaps_module_paths,
                remaps_test_modules,
                includes_source: includes.contains(&package),
                mounts_outside_directory: mounts.contains(&package),
                layout: CrateLayout {
                    package: package.clone(),
                    roots,
                    main_only,
                },
            };
            (package, std::sync::Arc::new(shape))
        })
        .collect()
}

impl CallIdentityMemos {
    /// #15277: the memoized workspace verdict of the `.into()` reading.
    pub(super) fn conversion_workspace_clear(&self, compute: impl FnOnce() -> bool) -> bool {
        *self.into_workspace_clear.get_or_init(compute)
    }

    /// #15277: the memoized file-level verdict of the `.into()` reading for
    /// the `From` owner `owner_id` (recomputed, not cached, if the lock is
    /// poisoned).
    pub(super) fn conversion_owner_clear(
        &self,
        owner_id: &str,
        compute: impl FnOnce() -> bool,
    ) -> bool {
        if let Ok(cache) = self.into_owner_clear.lock()
            && let Some(&found) = cache.get(owner_id)
        {
            return found;
        }
        let clear = compute();
        if let Ok(mut cache) = self.into_owner_clear.lock() {
            cache.insert(owner_id.to_string(), clear);
        }
        clear
    }

    /// Forget every memo: an index mutation (a new or replaced file, new
    /// functions) can change both the workspace shape answers and each
    /// owner's rival set, so a memo computed earlier must not survive it.
    /// Build-time inserts pay nothing (the memos are still empty); the
    /// producers never mutate a live index mid-analysis.
    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    /// The memoized workspace constant table, built by `build` on first use.
    pub(crate) fn workspace_constants(
        &self,
        build: impl FnOnce() -> ConstantTable,
    ) -> &ConstantTable {
        self.constants.get_or_init(build)
    }

    /// The memoized workspace `Drop` impl index, built by `build` on first use.
    pub(super) fn workspace_drop_impls(
        &self,
        build: impl FnOnce() -> super::element_field_pin::DropImplIndex,
    ) -> &super::element_field_pin::DropImplIndex {
        self.drop_impls.get_or_init(build)
    }
}

/// Workspace `const`/`static` items by name: file, masked initializer, and
/// the declared `T` of `: T` when the item states one (#8112).
pub(crate) type ConstantTable = BTreeMap<String, Vec<(std::path::PathBuf, String, Option<String>)>>;

/// The memoized (or freshly scanned) whole-index answers for `package`.
fn call_identity_shape(
    index: &RustIndex,
    package: Option<&str>,
) -> std::sync::Arc<PackageCallIdentityShape> {
    let shapes = index
        .call_identity_memos
        .shapes
        .get_or_init(|| scan_call_identity_shapes(index));
    shapes
        .get(&package.map(str::to_string))
        .cloned()
        .unwrap_or_else(|| {
            // A package with no indexed file: the per-package scans it
            // replaces both answered `false`/no-roots for this case.
            std::sync::Arc::new(PackageCallIdentityShape {
                remaps_module_paths: false,
                remaps_test_modules: false,
                includes_source: false,
                mounts_outside_directory: false,
                layout: CrateLayout {
                    package: package.map(str::to_string),
                    roots: None,
                    main_only: false,
                },
            })
        })
}

/// The owner's call identity for this analysis run, shared by every caller:
/// the related-test relation, the owner-return pin and the dependent-scope
/// pin-scope check all ask for the same (owner, index) answer, and the
/// identity's own per-test memo and scope parses are worth sharing across
/// probes (#7716). `None` exactly when a fresh [`OwnerCallIdentity::new`]
/// construction would also answer `None` (no same-package rival, a mixed
/// index, a `#[path]` remap, an unclassifiable layout).
pub(in crate::analysis) fn shared_owner_call_identity(
    index: &RustIndex,
    owner: &FunctionSummary,
) -> Option<std::sync::Arc<OwnerCallIdentity>> {
    shared_call_identity(index, owner, false)
}

/// Same-file helper identity is lexical, independent of Cargo target layout and
/// `#[path]` composition. It also checks a unique helper: a foreign module path
/// cannot borrow that helper merely because no indexed function shares its name.
pub(in crate::analysis) fn shared_same_file_helper_identity(
    index: &RustIndex,
    helper: &FunctionSummary,
) -> Option<std::sync::Arc<OwnerCallIdentity>> {
    shared_call_identity(index, helper, true)
}

fn shared_call_identity(
    index: &RustIndex,
    owner: &FunctionSummary,
    same_file_helper: bool,
) -> Option<std::sync::Arc<OwnerCallIdentity>> {
    let key = (same_file_helper, owner.id.0.clone());
    if let Some(memo) = index
        .call_identity_memos
        .identities
        .lock()
        .ok()
        .and_then(|identities| identities.get(&key).cloned())
    {
        return memo;
    }
    let built = if same_file_helper {
        OwnerCallIdentity::same_file_helper(owner, index)
    } else {
        OwnerCallIdentity::new(owner, index.functions().iter(), index)
    }
    .map(std::sync::Arc::new);
    // A poisoned lock only costs the sharing, never a wrong answer: the
    // fallback rebuilds fresh, exactly as before the memo existed.
    if let Ok(mut identities) = index.call_identity_memos.identities.lock() {
        // A concurrent miss may have stored its construction first; serve
        // the stored instance so the per-test memo and scope parses stay
        // shared, and drop this redundant twin.
        return identities.entry(key).or_insert(built).clone();
    }
    built
}

/// [`shared_owner_call_identity`] for an owner that may have no rival
/// (#9218): the identity used to settle a qualified call's spelled path.
fn shared_solo_owner_call_identity(
    index: &RustIndex,
    owner: &FunctionSummary,
) -> Option<std::sync::Arc<OwnerCallIdentity>> {
    let key = owner.id.0.clone();
    if let Some(memo) = index
        .call_identity_memos
        .solo_identities
        .lock()
        .ok()
        .and_then(|identities| identities.get(&key).cloned())
    {
        return memo;
    }
    let built = OwnerCallIdentity::new_with(owner, index.functions().iter(), index, true)
        .map(std::sync::Arc::new);
    if let Ok(mut identities) = index.call_identity_memos.solo_identities.lock() {
        return identities.entry(key).or_insert(built).clone();
    }
    built
}

/// The owner and its same-named, same-package module-level rivals.
pub(in crate::analysis) struct OwnerCallIdentity {
    name: String,
    /// The owner's crate within its package (`CrateLayout::class`).
    owner_crate: Option<String>,
    /// How the owner's package splits `src/` between its crates.
    layout: CrateLayout,
    owner_file: PathBuf,
    owner_package: Option<String>,
    /// Module path of each definition: the owner first. `None` when the
    /// definition could not be placed, so it matches every spelled path.
    definitions: Vec<Option<Vec<String>>>,
    memo: Mutex<BTreeMap<TestKey, CallTarget>>,
}

/// Which definitions a spelled path can name.
enum Matches {
    /// Any definition: the path does not narrow the set.
    Any,
    /// These definition indices (0 is the owner).
    Some(BTreeSet<usize>),
}

/// Stands in [`Matches::Some`] for a binding that is none of the indexed
/// definitions: a `const`, `static` or tuple-`struct` item of the name.
const ELSEWHERE: usize = usize::MAX;

impl Matches {
    fn none() -> Self {
        Self::Some(BTreeSet::new())
    }

    /// The name is bound to an item that is not one of the definitions.
    fn elsewhere() -> Self {
        Self::Some(BTreeSet::from([ELSEWHERE]))
    }

    fn union(self, other: Self) -> Self {
        match (self, other) {
            (Self::Some(mut left), Self::Some(right)) => {
                left.extend(right);
                Self::Some(left)
            }
            _ => Self::Any,
        }
    }
}

/// What one test's calls are resolved against: the test file's module
/// path, the lexical scopes around the test, and the identifiers that name
/// the owner's own crate from the test's crate.
struct TestScope {
    /// The test file's module path in the owner's crate; `None` when the
    /// test is in another crate (an integration test of the owner's
    /// library), whose `crate::`, `self::`, `super::` and local modules
    /// name nothing of the owner's crate.
    file_segments: Option<Vec<String>>,
    scopes: Option<Arc<NameScopes>>,
    crate_names: CrateNames,
}

/// How a test's crate names the owner's crate: the crate identifiers
/// themselves, and the paths another workspace member re-exports the owner
/// or its crate under (#15911).
#[derive(Clone, Debug, Default)]
struct CrateNames {
    names: BTreeSet<String>,
    reexports: Arc<MemberReexports>,
}

impl CrateNames {
    fn contains(&self, name: &str) -> bool {
        self.names.contains(name)
    }
}

/// One-hop `pub use` re-exports of the owner through the library root of
/// another workspace member the test's crate imports (#15911).
///
/// Bounded syntax over that member's crate root only: a facade root with any
/// glob `use`, an `extern crate` item, a module or import that rebinds the
/// owner's crate name, a `cfg`-gated or renamed item re-export, or a name
/// more than one `use` binds yields nothing for that name, and a chain
/// through a second member is never followed.
#[derive(Debug, Default)]
pub(crate) struct MemberReexports {
    /// `[member, name]` paths that name the owner's crate root
    /// (`pub use owner_crate as name;` in `member`'s root).
    crates: Vec<Vec<String>>,
    /// Members whose root re-exports the owner itself under its own name
    /// (`pub use owner_crate::module::owner;`), with the owner's module.
    items: Vec<(String, Vec<String>)>,
    /// The owner's own module, when it is established.
    owner_module: Option<Vec<String>>,
}

impl MemberReexports {
    /// The owner-crate module `path` names through a crate re-export.
    fn crate_module(&self, path: &[String], scope: &NameScope) -> Option<Vec<String>> {
        self.crates
            .iter()
            .find(|prefix| path.starts_with(prefix))
            .filter(|prefix| {
                !prefix
                    .first()
                    .is_some_and(|member| member_rebound(scope, member))
            })
            .map(|prefix| path[prefix.len()..].to_vec())
    }

    /// The owner's module when `qualifier` is exactly a member whose root
    /// re-exports the owner: `member::owner(..)` or `use member::owner;`.
    fn item_module(&self, qualifier: &[String], scope: &NameScope) -> Option<Vec<String>> {
        let [member] = qualifier else {
            return None;
        };
        self.items
            .iter()
            .find(|(name, _)| name == member && !member_rebound(scope, member))
            .map(|(_, module)| module.clone())
    }

    /// Whether an import whose module path is `module` reaches the owner's
    /// own module through a re-export: the member's item re-export, or its
    /// crate re-export followed by exactly the owner's module. A path that
    /// enters the owner's crate and ends in another module is not the owner.
    fn import_names_owner(&self, module: &[String], scope: &NameScope) -> bool {
        self.item_module(module, scope).is_some()
            || self
                .crate_module(module, scope)
                .is_some_and(|found| self.owner_module.as_deref() == Some(found.as_slice()))
    }
}

/// Whether `scope` binds `member` to something other than the member crate:
/// a rebinding as [`crate_name_rebound`] reads it, or a `mod` of that name,
/// which shadows the dependency for every path spelled in the scope.
fn member_rebound(scope: &NameScope, member: &str) -> bool {
    crate_name_rebound(scope, member) || scope.child_modules.contains(member)
}

/// Whether any walked scope rebinds the first segment of `path`. An import
/// inside a function body reads a `mod` its enclosing module declares.
fn first_segment_rebound(scopes: &NameScopes, path: &[String]) -> bool {
    path.first().is_some_and(|member| {
        scopes
            .scopes
            .iter()
            .any(|scope| member_rebound(scope, member))
    })
}

impl OwnerCallIdentity {
    /// One source file's module/function namespace, using the same scope and
    /// path resolver as repository owner identity. This grants no crate/target
    /// provenance and does not change the production-owner constructor.
    fn same_file_helper(helper: &FunctionSummary, index: &RustIndex) -> Option<Self> {
        if helper.item.container != FunctionContainer::Free || !helper.item.has_body {
            return None;
        }
        let mut definitions = vec![Some(definition_module_path(helper)?)];
        for function in index.functions().iter().filter(|function| {
            function.file == helper.file && function.name == helper.name && function.id != helper.id
        }) {
            match function.item.container {
                FunctionContainer::Free if function.item.has_body => {
                    definitions.push(definition_module_path(function));
                }
                FunctionContainer::Unknown => definitions.push(None),
                _ => {}
            }
        }
        Some(Self {
            name: helper.name.clone(),
            owner_crate: None,
            layout: CrateLayout::default(),
            owner_file: helper.file.clone(),
            owner_package: package_key_in(index, &helper.file),
            definitions,
            memo: Mutex::new(BTreeMap::new()),
        })
    }

    pub(in crate::analysis) fn resolve_same_file_call(
        &self,
        caller: &TestSummary,
        index: &RustIndex,
        qualifier: &[String],
    ) -> CallTarget {
        if caller.file != self.owner_file {
            return CallTarget::Unsettled;
        }
        let file_segments = file_module_segments(&caller.file);
        // A same-file lexical relation does not establish the external module
        // path of a non-root file included through `#[path]` or another target.
        if qualifier.first().is_some_and(|head| head == "crate")
            && file_segments
                .as_ref()
                .is_none_or(|segments| !segments.is_empty())
        {
            return CallTarget::Unsettled;
        }
        let scope = TestScope {
            file_segments,
            scopes: self.name_scopes(caller, index),
            crate_names: CrateNames::default(),
        };
        self.target_of(&self.resolve_spelled(qualifier, &scope))
    }

    /// `None` when the rule does not apply: the owner is not a placed
    /// module-level `fn`, no other module-level `fn` of its name exists in
    /// its crate among `same_named`, the package remaps a module file with
    /// `#[path]` (so the physical layout may not be the module path), the
    /// owner or a same-named rival sits in a `src/` module whose crate the
    /// roots' `mod` declarations do not settle, or a same-named definition
    /// is spelled in the other path form (absolute against relative).
    /// Callers then keep their prior behavior, which never grants new
    /// credit.
    pub(in crate::analysis) fn new<'a>(
        owner: &FunctionSummary,
        same_named: impl IntoIterator<Item = &'a FunctionSummary>,
        index: &RustIndex,
    ) -> Option<Self> {
        Self::new_with(owner, same_named, index, false)
    }

    /// [`Self::new`], or with `solo` an identity of the owner alone when it
    /// has no rival (#9218): every spelled path then settles on the owner
    /// exactly when it names the owner's module, and stays unsettled
    /// otherwise.
    fn new_with<'a>(
        owner: &FunctionSummary,
        same_named: impl IntoIterator<Item = &'a FunctionSummary>,
        index: &RustIndex,
        solo: bool,
    ) -> Option<Self> {
        if owner.item.container != FunctionContainer::Free {
            return None;
        }
        let owner_path = definition_module_path_in(index, owner)?;
        let owner_package = package_key_in(index, &owner.file);
        let owner_absolute = super::related_tests::path_is_absolute_form(&owner.file);
        let mut rivals = Vec::new();
        for function in same_named {
            if function.name != owner.name
                || (function.file == owner.file && function.start_line == owner.start_line)
            {
                continue;
            }
            if function.item.container == FunctionContainer::Free
                && super::related_tests::path_is_absolute_form(&function.file) != owner_absolute
            {
                // A mixed index cannot be told apart by package: rule off.
                return None;
            }
            if package_key_in(index, &function.file) == owner_package {
                rivals.push(function);
            }
        }
        if (rivals.is_empty() && !solo) || package_remaps_owner_module_paths(index, owner) {
            return None;
        }
        let layout = CrateLayout::new(index, owner_package.as_deref());
        let CrateClass::Crate(owner_crate) = layout.classify(index, &owner.file) else {
            return None;
        };
        let mut definitions = vec![Some(owner_path)];
        for function in rivals {
            match function.item.container {
                FunctionContainer::Free if function.item.has_body => {
                    match layout.classify(index, &function.file) {
                        // Only a library-shaped `src/` module is ambiguous,
                        // and it may compose into either root's crate.
                        CrateClass::Ambiguous if owner_crate == "lib" || owner_crate == "main" => {
                            return None;
                        }
                        CrateClass::Crate(class) if class == owner_crate => {
                            definitions.push(definition_module_path_in(index, function));
                        }
                        _ => {}
                    }
                }
                FunctionContainer::Unknown => definitions.push(None),
                _ => {}
            }
        }
        if definitions.len() < 2 && !solo {
            return None;
        }
        Some(Self {
            name: owner.name.clone(),
            owner_crate: Some(owner_crate),
            layout,
            owner_file: owner.file.clone(),
            owner_package,
            definitions,
            memo: Mutex::new(BTreeMap::new()),
        })
    }

    /// Whether `function` is one of the rivals this identity tells apart
    /// from the owner per test: a module-level `fn` of the owner's name in
    /// its package.
    /// Another crate's definition (an integration test's or a binary's
    /// root, an `extern` declaration without a body) is not settled here
    /// and keeps competing.
    pub(in crate::analysis) fn settles(
        &self,
        index: &RustIndex,
        function: &FunctionSummary,
    ) -> bool {
        function.name == self.name
            && function.item.container == FunctionContainer::Free
            && function.item.has_body
            && package_key_in(index, &function.file) == self.owner_package
            && self.layout.class(index, &function.file) == self.owner_crate
    }

    /// What `test`'s calls of the owner's name settle on, taken together:
    /// `Owner` when any call names the owner alone. Coarse, for related-test
    /// selection; a pin on one asserted call resolves that call with
    /// [`Self::resolve_call`].
    pub(in crate::analysis) fn resolve_test(
        &self,
        test: &TestSummary,
        index: &RustIndex,
    ) -> CallTarget {
        let key = (test.file.clone(), test.start_line, test.name.clone());
        if let Some(known) = self
            .memo
            .lock()
            .ok()
            .and_then(|memo| memo.get(&key).copied())
        {
            return known;
        }
        let target = self.resolve_test_uncached(test, index);
        if let Ok(mut memo) = self.memo.lock() {
            memo.insert(key, target);
        }
        target
    }

    /// What one call of the owner's name in `test`'s body, spelled with the
    /// module path `qualifier` (empty for a bare call), settles on.
    pub(in crate::analysis) fn resolve_call(
        &self,
        test: &TestSummary,
        index: &RustIndex,
        qualifier: &[String],
    ) -> CallTarget {
        let scope = self.test_scope(test, index);
        self.target_of(&self.resolve_spelled(qualifier, &scope))
    }

    fn resolve_test_uncached(&self, test: &TestSummary, index: &RustIndex) -> CallTarget {
        let qualifiers = call_qualifiers(&test.body, &self.name);
        if qualifiers.is_empty() {
            return CallTarget::Unsettled;
        }
        let scope = self.test_scope(test, index);
        let mut owner = false;
        let mut unsettled = false;
        for qualifier in qualifiers {
            let matches = match qualifier {
                None => Matches::Any,
                Some(segments) => self.resolve_spelled(&segments, &scope),
            };
            match self.target_of(&matches) {
                CallTarget::Owner => owner = true,
                CallTarget::Unsettled => unsettled = true,
                CallTarget::Other => {}
            }
        }
        if owner {
            CallTarget::Owner
        } else if unsettled || self.reached_without_a_call(&test.body, &scope) {
            CallTarget::Unsettled
        } else {
            CallTarget::Other
        }
    }

    /// Whether the test may reach the owner without a spelled call of its
    /// name: the owner passed as a value (`.map(crate::a::render)`, `let f =
    /// render;`) or called through a renaming import (`use crate::a::render
    /// as fast;`). Such a test is unsettled, never `Other`, so it keeps the
    /// name-only behavior; it never becomes `Owner` either.
    fn reached_without_a_call(&self, body: &str, test: &TestScope) -> bool {
        let reaches = |matches: Matches| self.target_of(&matches) != CallTarget::Other;
        if value_mentions(body, &self.name)
            .into_iter()
            .any(|qualifier| match qualifier {
                None => true,
                Some(segments) => reaches(self.resolve_spelled(&segments, test)),
            })
        {
            return true;
        }
        let Some(scopes) = test.scopes.as_deref() else {
            return false;
        };
        for scope in &scopes.scopes {
            if scope.block_rename_targets.contains(&self.name) {
                return true;
            }
            let base = test
                .file_segments
                .as_deref()
                .map(|file| join(file, &scope.modules));
            for import in &scope.imports {
                let UseBinding::Renamed(path) = &import.binding else {
                    continue;
                };
                let Some((original, module)) = path.split_last() else {
                    continue;
                };
                if *original != self.name || !mentions_word(body, &import.bound) {
                    continue;
                }
                let module = (!module.is_empty())
                    .then(|| use_target(module, base.as_deref(), scope, &test.crate_names))
                    .flatten();
                if reaches(self.matches_module(module)) {
                    return true;
                }
            }
        }
        false
    }

    fn name_scopes(&self, test: &TestSummary, index: &RustIndex) -> Option<Arc<NameScopes>> {
        if let Some(scopes) = index.proptest_name_scopes(test) {
            return Some(scopes);
        }
        index
            .source_syntax
            .get(index, &test.file)?
            .name_scopes(test)
    }

    fn test_scope(&self, test: &TestSummary, index: &RustIndex) -> TestScope {
        let scopes = self.name_scopes(test, index);
        // `crate::`, `self::`, `super::` and local modules name the owner's
        // modules only from the owner's own crate: same package, same crate
        // within it.
        let same_crate = self.owner_crate.is_some()
            && self.layout.class(index, &test.file) == self.owner_crate
            && package_key_in(index, &test.file) == self.owner_package;
        TestScope {
            file_segments: file_module_segments_in(index, &test.file).filter(|_| same_crate),
            scopes,
            crate_names: CrateNames {
                names: self.own_crate_names(test, index),
                reexports: member_reexports(
                    index,
                    &self.owner_file,
                    self.definitions.first().and_then(Option::as_deref),
                    &self.name,
                    test,
                ),
            },
        }
    }

    /// The identifiers that name the owner's own crate from `test`'s crate.
    /// Empty for a test composed into the owner's library itself, which
    /// cannot name its own crate by name. From an integration test of the
    /// owner's package: the root manifest's package and library names when
    /// the owner is the root package. From any other crate: the import
    /// names the manifests give the owner's library (`MemberCrates`).
    fn own_crate_names(&self, test: &TestSummary, index: &RustIndex) -> BTreeSet<String> {
        own_crate_names_of(
            &self.owner_file,
            self.owner_package.as_deref(),
            self.owner_crate.as_deref(),
            test,
            index,
        )
    }

    fn target_of(&self, matches: &Matches) -> CallTarget {
        let Matches::Some(set) = matches else {
            return CallTarget::Unsettled;
        };
        if set.is_empty() {
            return CallTarget::Unsettled;
        }
        // An unplaced definition matches every path, so it is in `set`
        // whenever a path could reach it.
        if set.contains(&0) {
            if set.len() == 1 {
                CallTarget::Owner
            } else {
                CallTarget::Unsettled
            }
        } else {
            CallTarget::Other
        }
    }

    fn resolve_spelled(&self, qualifier: &[String], test: &TestScope) -> Matches {
        let Some(scopes) = test.scopes.as_deref() else {
            return Matches::Any;
        };
        let file_segments = test.file_segments.as_deref();
        if qualifier.is_empty() {
            self.resolve_bare(file_segments, scopes, &test.crate_names)
        } else {
            self.resolve_qualified(qualifier, file_segments, scopes, &test.crate_names)
        }
    }

    /// The definitions a bare call binds to, scope by scope.
    fn resolve_bare(
        &self,
        file_segments: Option<&[String]>,
        scopes: &NameScopes,
        crate_names: &CrateNames,
    ) -> Matches {
        let name = self.name.as_str();
        let mut from_globs = Matches::none();
        for scope in &scopes.scopes {
            let base = file_segments.map(|file| join(file, &scope.modules));
            let base = base.as_deref();
            if scope.block_binds(name) {
                return Matches::Any;
            }
            let imports: Vec<&UseBinding> = scope.imports_of(name).collect();
            if !imports.is_empty() {
                let mut matches = Matches::none();
                for import in imports {
                    let found = match import {
                        UseBinding::Path(path) => match path.split_last() {
                            Some((_, module)) if !module.is_empty() => {
                                // An import does not rebind its own path prefix:
                                // `use thr::thr` imports a value from crate `thr`.
                                let mut import_scope = NameScope::clone(scope);
                                import_scope.imports.retain(|import| {
                                    !matches!(&import.binding, UseBinding::Path(bound) if bound == path)
                                });
                                // `use member::owner;` through the member's own
                                // re-export of the owner (#15911).
                                self.matches_module(
                                    use_target(module, base, &import_scope, crate_names).or_else(
                                        || {
                                            crate_names
                                                .reexports
                                                .item_module(module, &import_scope)
                                                .filter(|_| !first_segment_rebound(scopes, module))
                                        },
                                    ),
                                )
                            }
                            _ => Matches::Any,
                        },
                        UseBinding::Renamed(_) | UseBinding::Opaque => Matches::Any,
                    };
                    matches = matches.union(found);
                }
                return from_globs.union(matches);
            }
            if scope.value_items.contains(name) {
                // A `const`, `static` or tuple `struct` of the name binds the
                // bare call to itself (#14087). A module that also holds a
                // placed `fn` of the name (a `cfg` alternative) keeps both
                // readings; a function body's item is never the module's.
                let item = Matches::elsewhere();
                let here = match base {
                    Some(base) if !scope.fn_body && self.module_is_placed(base) => {
                        item.union(self.matches_module(Some(base.to_vec())))
                    }
                    _ => item,
                };
                return from_globs.union(here);
            }
            if scope.defines.contains(name) {
                return from_globs.union(self.matches_module(base.map(<[String]>::to_vec)));
            }
            if scope.fn_body {
                // A glob in a function body may bind the name there,
                // shadowing every enclosing module.
                if !scope.globs.is_empty() {
                    return Matches::Any;
                }
                continue;
            }
            let mut follows_super = false;
            for glob in &scope.globs {
                match glob {
                    Some(glob) if glob.len() == 1 && glob[0] == "super" => follows_super = true,
                    Some(glob) => {
                        from_globs = from_globs.union(self.matches_module(use_target(
                            glob,
                            base,
                            scope,
                            crate_names,
                        )))
                    }
                    None => return Matches::Any,
                }
            }
            if !follows_super {
                return match from_globs {
                    Matches::Some(set) if set.is_empty() => Matches::Any,
                    other => other,
                };
            }
        }
        Matches::Any
    }

    /// The definitions `a::b::name(..)` names, with `segments` the spelled
    /// `a::b`. A leading `crate`, `self` or `super` is resolved from the
    /// test's module. Any other leading segment must be bound: by a `use`
    /// in a scope around the test (resolved through its path, a rename
    /// included), by a `mod` declared there, or, failing both, by being one
    /// of the identifiers that name the owner's own crate. A segment bound
    /// by nothing ripr reads (a dependency's crate name, a glob) leaves the
    /// call unsettled.
    fn resolve_qualified(
        &self,
        segments: &[String],
        file_segments: Option<&[String]>,
        scopes: &NameScopes,
        crate_names: &CrateNames,
    ) -> Matches {
        let Some((first, rest)) = segments.split_first() else {
            return Matches::Any;
        };
        if matches!(first.as_str(), "crate" | "self" | "super") {
            let base = scopes
                .scopes
                .first()
                .zip(file_segments)
                .map(|(scope, file)| join(file, &scope.modules));
            return self.matches_module(base.and_then(|base| keyword_module(segments, &base)));
        }
        if first == "Self" {
            return Matches::Any;
        }
        // Modules a glob of the owner's own crate can bring in under `first`
        // (`use mycrate::*;` makes `b::render(..)` the crate's `b`).
        let mut from_globs = Matches::none();
        for scope in &scopes.scopes {
            let base = file_segments.map(|file| join(file, &scope.modules));
            let base = base.as_deref();
            if scope.block_binds(first) {
                return Matches::Any;
            }
            let imports: Vec<&UseBinding> = scope.imports_of(first).collect();
            if !imports.is_empty() {
                let [binding] = imports.as_slice() else {
                    return Matches::Any;
                };
                // A nearer glob may bind `first` to a different module than
                // this outer import; which wins is not read, so fail closed.
                if !matches!(&from_globs, Matches::Some(set) if set.is_empty()) {
                    return Matches::Any;
                }
                let module = match binding {
                    UseBinding::Path(path) | UseBinding::Renamed(path) => {
                        use_target(path, base, scope, crate_names)
                    }
                    UseBinding::Opaque => None,
                };
                return self.matches_module(module.map(|module| join(&module, rest)));
            }
            if scope.child_modules.contains(first) {
                return self.matches_module(base.map(|base| join(base, segments)));
            }
            if scope.defines.contains(first) {
                return Matches::Any;
            }
            if scope.fn_body {
                if !scope.globs.is_empty() {
                    return Matches::Any;
                }
                continue;
            }
            let mut follows_super = false;
            for glob in &scope.globs {
                match glob {
                    Some(glob) if glob.len() == 1 && glob[0] == "super" => follows_super = true,
                    // A glob that names a module of the owner's crate can
                    // bring in only that module's child modules, so a placed
                    // `<glob>::<first>` is what `first` may name. Any other
                    // glob (a dependency, an unreadable prefix) may bring the
                    // segment in from somewhere ripr cannot see.
                    Some(glob) => match use_target(glob, base, scope, crate_names) {
                        Some(module) => {
                            let candidate = join(&module, segments);
                            if self.module_is_placed(&candidate) {
                                from_globs = from_globs.union(self.matches_module(Some(candidate)));
                            }
                        }
                        None => return Matches::Any,
                    },
                    None => return Matches::Any,
                }
            }
            if !follows_super {
                break;
            }
        }
        let by_crate_name = crate_names.contains(first);
        let named = if by_crate_name {
            self.matches_module(Some(rest.to_vec()))
        } else {
            // `member::owner(..)` or `member::name::..::owner(..)` through
            // that member's re-export of the owner or of its crate (#15911).
            // No walked scope bound `first`; a scope further out that
            // rebinds it still fails closed.
            let unbound = scopes
                .scopes
                .iter()
                .all(|scope| !member_rebound(scope, first));
            scopes
                .scopes
                .first()
                .filter(|_| unbound)
                .and_then(|scope| {
                    crate_names
                        .reexports
                        .crate_module(segments, scope)
                        .or_else(|| crate_names.reexports.item_module(segments, scope))
                })
                .map_or_else(Matches::none, |module| self.matches_module(Some(module)))
        };
        match from_globs.union(named) {
            // Nothing placed was named: the segment is bound by nothing
            // ripr reads.
            Matches::Some(set) if set.is_empty() => Matches::Any,
            found => found,
        }
    }

    /// Whether some placed definition sits directly in the crate-anchored
    /// `module`.
    fn module_is_placed(&self, module: &[String]) -> bool {
        self.definitions
            .iter()
            .flatten()
            .any(|path| path.as_slice() == module)
    }

    /// The definitions declared directly in the crate-anchored `module`;
    /// `Any` when the module could not be resolved. An unplaced definition
    /// matches every module, so a module that matches no placed definition
    /// (a re-export module, a path ripr misread) is `Any` too: an unplaced
    /// rival alone never settles a call away from the owner.
    fn matches_module(&self, module: Option<Vec<String>>) -> Matches {
        let Some(module) = module else {
            return Matches::Any;
        };
        if !self
            .definitions
            .iter()
            .flatten()
            .any(|path| *path == module)
        {
            return Matches::Any;
        }
        let set = self
            .definitions
            .iter()
            .enumerate()
            .filter(|(_, path)| path.as_ref().is_none_or(|path| *path == module))
            .map(|(index, _)| index)
            .collect();
        Matches::Some(set)
    }
}

/// The crate-anchored module a `use` path in `scope` names, whose module is
/// `base`. Its first segment must be `crate`, `self` or `super`, a `mod`
/// declared in that same scope, or one of the owner's own crate names;
/// anything else (a dependency, a name a glob brings in) is `None`.
fn use_target(
    path: &[String],
    base: Option<&[String]>,
    scope: &NameScope,
    crate_names: &CrateNames,
) -> Option<Vec<String>> {
    let first = path.first()?;
    match first.as_str() {
        "crate" | "self" | "super" => keyword_module(path, base?),
        "Self" => None,
        _ if scope.child_modules.contains(first) => Some(join(base?, path)),
        _ if crate_names.contains(first) && !crate_name_rebound(scope, first) => {
            Some(path[1..].to_vec())
        }
        _ => crate_names.reexports.crate_module(path, scope),
    }
}

/// Whether `scope` binds the crate-name identifier `name` to something other
/// than the crate itself (`use other_dep as globs;`), so a path starting with
/// it no longer names the owner's crate.
fn crate_name_rebound(scope: &NameScope, name: &str) -> bool {
    scope.block_binds(name)
        || scope.defines.contains(name)
        || scope
            .imports_of(name)
            .any(|binding| !matches!(binding, UseBinding::Path(path) if path.len() == 1))
}

/// The crate-anchored module of a path that starts with `crate`, `self` or
/// `super`, spelled in module `base`.
fn keyword_module(path: &[String], base: &[String]) -> Option<Vec<String>> {
    match path.first()?.as_str() {
        "crate" => Some(path[1..].to_vec()),
        "self" => Some(join(base, &path[1..])),
        "super" => {
            let supers = path.iter().take_while(|s| *s == "super").count();
            let kept = base.len().checked_sub(supers)?;
            Some(join(&base[..kept], &path[supers..]))
        }
        _ => None,
    }
}

fn join(left: &[String], right: &[String]) -> Vec<String> {
    left.iter().chain(right).cloned().collect()
}

/// Whether any file of `package` carries a `#[path]` attribute (bare or
/// inside `cfg_attr`), which may remap a module file away from the layout
/// [`file_module_segments`] reads. A raw scan: a match inside a string or
/// comment only switches the rule off.
fn package_remaps_module_paths(index: &RustIndex, package: Option<&str>) -> bool {
    let shape = call_identity_shape(index, package);
    shape.remaps_module_paths || shape.remaps_test_modules
}

/// Whether a `#[path]` in `package` may move a module path of `owner`'s
/// crate: any remap outside `tests/`, or a `tests/` remap when the owner
/// itself lives under `tests/` (#12771).
fn package_remaps_owner_module_paths(index: &RustIndex, owner: &FunctionSummary) -> bool {
    let shape = call_identity_shape(index, package_key_in(index, &owner.file).as_deref());
    shape.remaps_module_paths || (shape.remaps_test_modules && under_tests_dir(&owner.file))
}

/// Whether `source` invokes `include!` (not `include_str!` or
/// `include_bytes!`, which yield a value and no item). A source that
/// mentions the word and does not parse cleanly counts.
fn source_includes_a_file(source: &str) -> bool {
    use ra_ap_syntax::{AstNode, ast};
    if !source.contains("include") {
        return false;
    }
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(source) else {
        return true;
    };
    parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::MacroCall::cast)
        .any(|call| {
            call.path()
                .and_then(|path| path.segment())
                .and_then(|segment| segment.name_ref())
                .is_none_or(|name| name.text().trim_start_matches("r#") == "include")
        })
}

/// Whether `file`'s package compiles every file into the crate its location
/// shows: no `#[path]` that leaves its directory and no `include!`.
fn package_compiles_files_in_place(index: &RustIndex, file: &Path) -> bool {
    let shape = call_identity_shape(index, package_key(file).as_deref());
    !(shape.mounts_outside_directory || shape.includes_source)
}

/// Whether `test` is in an integration-test crate (a file under `tests/`)
/// of a package that compiles every file in place, so it sees only what
/// other crates export.
pub(super) fn is_plain_integration_test(index: &RustIndex, test: &TestSummary) -> bool {
    is_plain_integration_test_file(index, &test.file)
}

/// [`is_plain_integration_test`] for any function of the file.
pub(super) fn is_plain_integration_test_file(index: &RustIndex, file: &Path) -> bool {
    under_tests_dir(file) && package_compiles_files_in_place(index, file)
}

/// Whether every `path = ..` in `source` is followed by a string literal
/// that stays below the declaring file's directory: not empty, not absolute,
/// no drive, backslash or `..` segment. A raw scan, so a `#[path]` inside a
/// macro body or a `cfg_attr` is read too; a `path =` with any other value
/// fails closed, and one in a comment or string can only fail closed.
fn path_literals_stay_below(source: &str) -> bool {
    let mut rest = source;
    while let Some(at) = rest.find("path") {
        let before = &rest[..at];
        let after = rest[at + "path".len()..].trim_start();
        rest = &rest[at + "path".len()..];
        if before.chars().next_back().is_some_and(is_ident_char) {
            continue;
        }
        let Some(value) = after.strip_prefix('=') else {
            continue;
        };
        if value.starts_with('=') {
            continue;
        }
        let Some(literal) = value
            .trim_start()
            .strip_prefix('"')
            .and_then(|text| text.split_once('"'))
            .map(|(literal, _)| literal)
        else {
            return false;
        };
        if literal.is_empty()
            || literal.starts_with('/')
            || literal.contains(['\\', ':'])
            || literal.split('/').any(|segment| segment == "..")
        {
            return false;
        }
    }
    true
}

/// #15932: whether `owner` is a module-level function or inherent method
/// that only its own crate can name. A function that is not `pub` (private,
/// `pub(crate)`, `pub(super)`, `pub(in ..)`) cannot be re-exported, so a call
/// of its name in an integration test ([`is_plain_integration_test`]) runs
/// some other function (`tokio::time::sleep`, not the crate-private
/// `runtime::jspi::sleep`).
///
/// Answers `false`, keeping the name-only relation, whenever the files do
/// not settle that: the owner is not a `src/` function with one readable
/// declaration; a `#[path]` that leaves its directory or an `include!` in
/// its package may compile a file into a crate its location does not show;
/// or the owner, its `impl` or a module around it carries an attribute that
/// may export or rewrite it (`#[no_mangle]`, `#[wasm_bindgen]`), or it
/// declares a foreign ABI.
pub(super) fn owner_is_private_to_its_crate(index: &RustIndex, owner: &FunctionSummary) -> bool {
    use ra_ap_syntax::{AstNode, ast, ast::HasVisibility};
    if !matches!(
        owner.item.container,
        FunctionContainer::Free | FunctionContainer::Inherent { .. }
    ) || !owner.item.has_body
        || under_tests_dir(&owner.file)
        || crate_class(&owner.file).is_none()
        || !package_compiles_files_in_place(index, &owner.file)
    {
        return false;
    }
    let Some(declaration) = super::transitive_reach::indexed_declaration(index, owner) else {
        return false;
    };
    // Every inert attribute is a single-segment name; `unsafe(..)` reads as
    // the attribute it wraps and `cfg_attr(..)` as itself, so neither is
    // inert.
    let inert = |attribute: ast::Attr| {
        attribute
            .simple_name()
            .is_some_and(|name| name == "cfg" || super::reach::owner_attribute_is_inert(&name))
    };
    declaration
        .visibility()
        .is_none_or(|visibility| visibility.syntax().text() != "pub")
        // A foreign ABI is called from outside Rust.
        && declaration.abi().is_none()
        && declaration
            .syntax()
            .ancestors()
            .all(|node| node.children().filter_map(ast::Attr::cast).all(inert))
}

/// Whether every `#[path]` in `source` only selects between the two files of
/// a complementary `cfg` pair: top-level out-of-line `#[cfg(P)]` /
/// `#[cfg(not(P))]` declarations of one module name, each carrying exactly one
/// `#[path = "..."]` and no other `cfg`, and `P` is not the `test` predicate
/// (#8999). Such a pair is one module compiled from one of two files, so a
/// file's own location still tells its same-named functions apart from the
/// other alternative's; module paths derived from file names are never
/// spelled by a call, so a spelled path cannot settle on the wrong file. Any
/// other `#[path]`, a `cfg_attr`, an inline module, a nested declaration, a
/// parse error, or a backslash anywhere in a gate fails closed (`false`).
fn path_attributes_only_select_cfg_alternatives(source: &str) -> bool {
    use ra_ap_syntax::{
        AstNode,
        ast::{self, HasAttrs, HasModuleItem, HasName},
    };
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(source) else {
        return false;
    };
    let file = parse.tree();
    let mut gates: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut declared_path_attributes = 0usize;
    for item in file.items() {
        let ast::Item::Module(module) = item else {
            continue;
        };
        let mut path_count = 0usize;
        let mut gate: Option<String> = None;
        for attr in module.attrs() {
            let text = attr.syntax().text().to_string();
            let compact: String = text.chars().filter(|ch| !ch.is_whitespace()).collect();
            if attribute_sets_path(&text) {
                // Only a bare `#[path = ".."]`; `cfg_attr(.., path = ..)` and
                // any other carrier of `path =` fail closed.
                if !compact.starts_with("#[path=") {
                    return false;
                }
                path_count += 1;
                continue;
            }
            let Some(predicate) = compact
                .strip_prefix("#[cfg(")
                .and_then(|rest| rest.strip_suffix(")]"))
            else {
                continue;
            };
            if gate.replace(predicate.to_string()).is_some() {
                return false;
            }
        }
        if path_count == 0 {
            continue;
        }
        let Some(gate) = gate else { return false };
        if path_count != 1
            || module.item_list().is_some()
            || gate.contains('\\')
            || gate == "test"
            || gate == "not(test)"
        {
            return false;
        }
        let Some(name) = module.name() else {
            return false;
        };
        declared_path_attributes += 1;
        gates.entry(name.text().to_string()).or_default().push(gate);
    }
    // A `#[path]` inside a macro invocation or `macro_rules!` body is raw
    // tokens, not an `Attr` node, so the count below cannot see it.
    if file
        .syntax()
        .descendants()
        .filter_map(ast::TokenTree::cast)
        .any(|tree| has_path_attribute(&tree.syntax().text().to_string()))
    {
        return false;
    }
    // Every `#[path]` of the file sits on one of those declarations.
    let total_path_attributes = file
        .syntax()
        .descendants()
        .filter_map(ast::Attr::cast)
        .filter(|attr| attribute_sets_path(&attr.syntax().text().to_string()))
        .count();
    total_path_attributes == declared_path_attributes
        && declared_path_attributes > 0
        && gates.values().all(|pair| match pair.as_slice() {
            [left, right] => {
                right.strip_prefix("not(").and_then(|r| r.strip_suffix(')')) == Some(left)
                    || left.strip_prefix("not(").and_then(|r| r.strip_suffix(')')) == Some(right)
            }
            _ => false,
        })
}

/// Whether every `#[path]` in a `tests/` file is a plain `#[path = ".."]` on
/// a module declaration whose literal stays below the declaring directory: no
/// `..` segment, no absolute or drive path, no backslash (#12771). Such a remap
/// only mounts files below that directory into its integration-test crate, so
/// it cannot move the module path of an owner or rival read from `src/`
/// (a file mounted from a nested `src/` under `tests/` is classified by its
/// own package key, as it was before this rule). A `#[path]` inside a macro body, a `cfg_attr` carrier, a
/// parse error or any other shape fails closed (`false`).
fn path_attributes_stay_in_test_dir(source: &str) -> bool {
    use ra_ap_syntax::{
        AstNode,
        ast::{self, HasAttrs},
    };
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(source) else {
        return false;
    };
    let file = parse.tree();
    if file
        .syntax()
        .descendants()
        .filter_map(ast::TokenTree::cast)
        .any(|tree| has_path_attribute(&tree.syntax().text().to_string()))
    {
        return false;
    }
    let mut accepted = 0usize;
    for module in file.syntax().descendants().filter_map(ast::Module::cast) {
        for attr in module.attrs() {
            let text = attr.syntax().text().to_string();
            if !attribute_sets_path(&text) {
                continue;
            }
            let compact: String = text.chars().filter(|ch| !ch.is_whitespace()).collect();
            let Some(value) = compact
                .strip_prefix("#[path=\"")
                .and_then(|rest| rest.strip_suffix("\"]"))
            else {
                return false;
            };
            if value.is_empty()
                || value.starts_with('/')
                || value.contains(['\\', ':', '"'])
                || value.split('/').any(|segment| segment == "..")
            {
                return false;
            }
            accepted += 1;
        }
    }
    let total = file
        .syntax()
        .descendants()
        .filter_map(ast::Attr::cast)
        .filter(|attr| attribute_sets_path(&attr.syntax().text().to_string()))
        .count();
    accepted > 0 && total == accepted
}

pub(super) fn has_path_attribute(source: &str) -> bool {
    let bytes = source.as_bytes();
    let skip_space = |mut at: usize| {
        while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
            at += 1;
        }
        at
    };
    for (hash, _) in source.match_indices('#') {
        let mut at = skip_space(hash + 1);
        if bytes.get(at) == Some(&b'!') {
            at = skip_space(at + 1);
        }
        if bytes.get(at) != Some(&b'[') {
            continue;
        }
        let open = at;
        let mut depth = 0usize;
        let mut close = None;
        for (offset, byte) in bytes[open..].iter().enumerate() {
            match byte {
                b'[' => depth += 1,
                b']' => {
                    depth -= 1;
                    if depth == 0 {
                        close = Some(open + offset);
                        break;
                    }
                }
                _ => {}
            }
        }
        let attribute = &source[open + 1..close.unwrap_or(source.len())];
        if attribute_sets_path(attribute) {
            return true;
        }
    }
    false
}

/// Rust identifiers continue with any XID_Continue char, which includes
/// combining marks (`mo\u{301}dulo`) and connector punctuation. Every
/// non-ASCII char counts as identifier-continuing, so a boundary is never
/// found inside a longer name (fails closed).
fn is_ident_char(ch: char) -> bool {
    !ch.is_ascii() || ch.is_ascii_alphanumeric() || ch == '_'
}

/// Whether the char ending just before byte `at` continues an identifier.
/// Char-aware, so `dulo` inside `módulo` is not read as a whole word.
fn ident_char_before(text: &str, at: usize) -> bool {
    text.get(..at)
        .and_then(|before| before.chars().next_back())
        .is_some_and(is_ident_char)
}

/// Whether the char starting at byte `at` continues an identifier.
fn ident_char_at(text: &str, at: usize) -> bool {
    text.get(at..)
        .and_then(|rest| rest.chars().next())
        .is_some_and(is_ident_char)
}

/// Whether the attribute text holds `path =` as a whole word.
fn attribute_sets_path(attribute: &str) -> bool {
    attribute.match_indices("path").any(|(start, _)| {
        let end = start + "path".len();
        if ident_char_before(attribute, start) {
            return false;
        }
        let tail = attribute[end..].trim_start();
        tail.starts_with('=') && !tail.starts_with("==")
    })
}

/// The module path of a definition: its file's module segments, then the
/// inline modules its parser id records. `None` when either is unknown or
/// the id is not a parser id of a module-level item.
pub(super) fn definition_module_path(function: &FunctionSummary) -> Option<Vec<String>> {
    module_path_of(function, false)
}

/// Shared reader: with `through_impl`, the module path of a method is the
/// path of the module that holds its `impl` block (the segments before the
/// first `impl ` segment); otherwise an impl member has no module-level path.
fn module_path_of(function: &FunctionSummary, through_impl: bool) -> Option<Vec<String>> {
    module_path_from(
        file_module_segments(&function.file)?,
        function,
        through_impl,
    )
}

/// [`definition_module_path`] that reads a manifest-declared `[lib] path`
/// root (#14495). The file a package's `[lib] path` names is its library's
/// crate root, so a definition there has the empty module path plus its
/// inline modules. A crate root owns its directory the way `src/lib.rs`
/// owns `src/`, so a file below the root's directory takes its segments
/// relative to that directory (`source/pricing.rs` is `pricing` under
/// `source/entry.rs`). A package with a `#[path]` remap keeps the rule off
/// at the callers, as for the default layout. Every other file keeps the
/// path-shape segments.
pub(super) fn definition_module_path_in(
    index: &RustIndex,
    function: &FunctionSummary,
) -> Option<Vec<String>> {
    match custom_lib_root_reading(index, &function.file) {
        CustomRootReading::Placed(segments) => module_path_from(segments, function, false),
        CustomRootReading::Unplaced => None,
        CustomRootReading::NotBelowRoot => definition_module_path(function),
    }
}

/// [`file_module_segments`] read the way [`definition_module_path_in`]
/// reads definitions, so a test module's own path and the owner's path
/// below a `[lib] path` root are compared in one reading (#14495 review).
fn file_module_segments_in(index: &RustIndex, file: &Path) -> Option<Vec<String>> {
    match custom_lib_root_reading(index, file) {
        CustomRootReading::Placed(segments) => Some(segments),
        CustomRootReading::Unplaced => None,
        CustomRootReading::NotBelowRoot => file_module_segments(file),
    }
}

/// How a file reads against its package's `[lib] path` root (#14495).
enum CustomRootReading {
    /// The package has no custom root, or the file is not below it: the
    /// path-shape reading applies.
    NotBelowRoot,
    /// The file's module segments below the root.
    Placed(Vec<String>),
    /// The file sits below the root, but which crate composes it is not
    /// established, so it names no module path at all (fail-closed).
    Unplaced,
}

/// A file below a custom library root: its package key and module segments.
struct CustomRootPlacement {
    package: Option<String>,
    segments: Vec<String>,
    /// The file sits under the package's own `src/` directory.
    under_src: bool,
    /// The file sits beside a binary root in a symlinked `src` directory.
    shares_binary: bool,
}

fn custom_lib_root_reading(index: &RustIndex, file: &Path) -> CustomRootReading {
    let Some(placement) = custom_lib_root_placement(index, file) else {
        return CustomRootReading::NotBelowRoot;
    };
    // With `src/main.rs` and no `src/lib.rs`, the layout gives every `src/`
    // module to the binary, whose paths start at `src/main.rs`, while the
    // custom root may compose the same file as a library module. Neither
    // reading is established, so neither names the owner (#14495 review).
    // A root whose modules sit outside `src/` shares no file with the
    // binary, so its files stay placed.
    if placement.shares_binary {
        return CustomRootReading::Unplaced;
    }
    if placement.under_src
        && call_identity_shape(index, placement.package.as_deref())
            .layout
            .main_only
    {
        return CustomRootReading::Unplaced;
    }
    CustomRootReading::Placed(placement.segments)
}

/// [`package_key`] that reads a file below a custom library root as part of
/// the package that declares the root: `core/source/pricing.rs` under
/// `core/Cargo.toml`'s `[lib] path = "source/entry.rs"` is package `core/`,
/// which the path shape cannot tell without a `src/` or `tests/` component
/// (#14495).
fn package_key_in(index: &RustIndex, file: &Path) -> Option<String> {
    match custom_lib_root_placement(index, file) {
        Some(placement) => placement.package,
        None => package_key(file),
    }
}

/// The placement of `file` below its package's custom library root, or
/// `None` when the package has no custom root or `file` is not under the
/// root's module directory.
fn custom_lib_root_placement(index: &RustIndex, file: &Path) -> Option<CustomRootPlacement> {
    if super::related_tests::path_is_absolute_form(file) {
        return None;
    }
    let custom = index.member_crates.custom_lib_path_root_of(file)?;
    let normalized = super::related_tests::normalize_path(file);
    let root = super::related_tests::normalize_path(&custom.crate_root);
    let package = super::related_tests::normalize_path(&custom.package);
    let package_prefix = if package.is_empty() {
        String::new()
    } else {
        format!("{package}/")
    };
    let in_package = normalized.strip_prefix(&package_prefix)?;
    let placed = |segments: Vec<String>| CustomRootPlacement {
        package: (!package.is_empty()).then(|| package_prefix.clone()),
        segments,
        under_src: in_package.starts_with("src/"),
        shares_binary: false,
    };
    if normalized == root {
        return Some(placed(Vec::new()));
    }
    // Other targets' paths never hold the library's modules. They are fixed
    // relative to the package directory, not to the root's directory, so a
    // nested root keeps a `tests` or `main` module of its own (#14495 review).
    if ["tests/", "benches/", "examples/", "src/bin/"]
        .iter()
        .any(|target| in_package.starts_with(target))
        || matches!(in_package, "src/main.rs" | "build.rs")
    {
        return None;
    }
    let module_dir = super::related_tests::normalize_path(&custom.module_dir);
    let directory = if module_dir.is_empty() {
        String::new()
    } else {
        format!("{module_dir}/")
    };
    let body = normalized.strip_prefix(&directory)?;
    // A symlinked `src` directory holds the binary targets too, under the
    // name the link resolves to (#15909).
    let linked_src = custom.module_dir != custom.package.join("src")
        && custom.declared_root.parent() == Some(custom.package.join("src").as_path());
    if linked_src && (body == "main.rs" || body.starts_with("bin/")) {
        return None;
    }
    let mut segments: Vec<String> = body
        .strip_suffix(".rs")?
        .split('/')
        .map(str::to_string)
        .collect();
    if segments.last().is_some_and(|last| last == "mod") {
        segments.pop();
    }
    // Beside that binary root, a module file may belong to either crate. The
    // literal `src/` layout scan cannot read the roots through the link, so
    // read them here as `CrateLayout::classify` does: the module stays the
    // library's only when the library root declares its first segment and
    // the binary root readably does not (#16068). Anything else names no
    // module path (fail-closed, #16042 review).
    let shares_binary = linked_src
        && index
            .files()
            .get(&custom.module_dir.join("main.rs"))
            .is_some_and(|main| {
                let declares = |source: Option<&str>, first: &str| {
                    source
                        .and_then(declared_first_segments)
                        .map(|names| names.contains(first))
                };
                let lib = index.files().get(&custom.crate_root);
                let first = segments.first().map(String::as_str).unwrap_or_default();
                !matches!(
                    (
                        declares(lib.map(|lib| &*lib.data().source), first),
                        declares(Some(&main.data().source), first),
                    ),
                    (Some(true), Some(false))
                )
            });
    (!segments.is_empty()).then(|| CustomRootPlacement {
        shares_binary,
        ..placed(segments)
    })
}

fn module_path_from(
    mut path: Vec<String>,
    function: &FunctionSummary,
    through_impl: bool,
) -> Option<Vec<String>> {
    let prefix = format!("{}::", crate::analysis::stable_path_text(&function.file));
    let rest = function.id.0.strip_prefix(&prefix)?;
    let mut segments: Vec<&str> = rest.split("::").collect();
    if segments.pop()? != function.name {
        return None;
    }
    if let Some(at) = segments
        .iter()
        .position(|segment| segment.starts_with("impl "))
    {
        if !through_impl {
            return None;
        }
        segments.truncate(at);
    }
    // Scopes record plain names (`r#b` and `b` are one module), so the
    // definition's path drops the raw prefix the parser id keeps.
    path.extend(
        segments
            .into_iter()
            .map(|segment| segment.strip_prefix("r#").unwrap_or(segment).to_string()),
    );
    Some(path)
}

/// [`root_library_item_module_path`] for a function that may be an impl
/// member: the module that holds its `impl` block (#8999). The same
/// declared-exactly-once and no-`#[path]`-remap refusals apply.
pub(super) fn root_library_member_module_path(
    index: &RustIndex,
    function: &FunctionSummary,
) -> Option<Vec<String>> {
    let module = module_path_of(function, true)?;
    if module.is_empty() {
        return Some(module);
    }
    if package_remaps_module_paths(index, None)
        || module
            .iter()
            .any(|segment| module_declaration_is_ambiguous(index, segment, false))
    {
        return None;
    }
    Some(module)
}

/// Bind a method-entry receiver's plain type name using the same lexical
/// import/module authority as free-call identity. This grants reach only;
/// the caller must separately establish the receiver expression's type.
pub(super) fn inherent_entry_type_identity(
    index: &RustIndex,
    owner: &FunctionSummary,
) -> Option<OwnerCallIdentity> {
    use ra_ap_syntax::{AstNode, ast, ast::HasName};
    let FunctionContainer::Inherent { self_ty } = &owner.item.container else {
        return None;
    };
    let source = &index.files().get(&owner.file)?.source;
    let owner_snapshot = index.source_syntax.get(index, &owner.file)?;
    if source_may_splice_items(source, true)
        || !entry_attributes_preserve_items(owner_snapshot.tree()?.syntax())
    {
        return None;
    }
    let signature =
        crate::analysis::syntax::fn_signature::owner_signature_at_line(source, owner.start_line)?;
    if signature.name != owner.name
        || signature.receiver != Some(crate::analysis::syntax::fn_signature::OwnerReceiver::Ref)
        || !matches!(&signature.container,
            crate::analysis::syntax::fn_signature::OwnerContainer::Inherent { self_type }
                if self_type == self_ty)
        || super::owner_pin::method_may_dispatch_through_prelude(&owner.name)
    {
        return None;
    }
    if !super::helper_transfer::is_identifier(self_ty)
        || package_key_in(index, &owner.file).is_some()
        || package_remaps_module_paths(index, None)
        || super::owner_pin::target_root(&owner.file, index, &BTreeSet::new())?
            != Path::new("src/lib.rs")
    {
        return None;
    }
    let module = root_library_member_module_path(index, owner)?;
    if !library_module_path_is_bound(index, owner, &module) {
        return None;
    }
    // A unique spelling alone is insufficient: find the declared type in the
    // impl's own module. Aliases, generics and namesakes remain unestablished.
    let mut declarations = 0;
    for (file, facts) in index.files().iter() {
        if !facts.source.contains(self_ty) {
            continue;
        }
        let snapshot = index.source_syntax.get(index, file)?;
        let tree = snapshot.tree()?;
        for node in tree.syntax().descendants() {
            let Some(name) = ast::AnyHasName::cast(node.clone()).and_then(|item| item.name())
            else {
                continue;
            };
            if name.text().trim_start_matches("r#") != self_ty {
                continue;
            }
            if file != &owner.file
                || !(ast::Struct::can_cast(node.kind())
                    || ast::Enum::can_cast(node.kind())
                    || ast::Union::can_cast(node.kind()))
                || node
                    .children()
                    .any(|child| ast::GenericParamList::can_cast(child.kind()))
                || !entry_data_declaration_is_unambiguous(&node)
                || node
                    .ancestors()
                    .any(|ancestor| ast::BlockExpr::can_cast(ancestor.kind()))
            {
                return None;
            }
            let mut inline: Vec<String> = node
                .ancestors()
                .filter_map(ast::Module::cast)
                .filter_map(|item| item.name().map(|name| name.text().to_string()))
                .collect();
            inline.reverse();
            if join(&file_module_segments(file)?, &inline) != module {
                return None;
            }
            declarations += 1;
        }
    }
    if declarations != 1 {
        return None;
    }
    Some(OwnerCallIdentity {
        name: self_ty.clone(),
        owner_crate: Some("lib".to_string()),
        layout: CrateLayout::new(index, None),
        owner_file: owner.file.clone(),
        owner_package: None,
        definitions: vec![Some(module)],
        memo: Mutex::new(BTreeMap::new()),
    })
}

fn entry_attributes_preserve_items(source: &ra_ap_syntax::SyntaxNode) -> bool {
    use ra_ap_syntax::{AstNode, ast};
    source
        .descendants()
        .filter_map(ast::Attr::cast)
        .all(|attr| {
            let text = attr.syntax().text().to_string();
            text.chars()
                .filter(|ch| !ch.is_whitespace())
                .collect::<String>()
                == "#[test]"
                || crate::analysis::facts::cfg_predicates::attribute_preserves_source_items(&text)
        })
}

/// A syntactic data declaration cannot establish an import's kind if a cfg,
/// rewriting attribute or another declaration/import can select a trait there.
fn entry_data_declaration_is_unambiguous(node: &ra_ap_syntax::SyntaxNode) -> bool {
    use ra_ap_syntax::{AstNode, ast};
    if !crate::analysis::syntax::supported_targeted_item_context(node)
        || node.ancestors().any(|ancestor| {
            ancestor
                .children()
                .filter_map(ast::Attr::cast)
                .any(|attr| matches!(attr.simple_name().as_deref(), Some("cfg" | "cfg_attr")))
        })
    {
        return false;
    }
    data_declaration_name_is_unambiguous(node)
}

/// Same-scope declaration/import authority only. Callers separately establish
/// whether this item's attributes and enclosing context preserve its kind.
pub(super) fn data_declaration_name_is_unambiguous(node: &ra_ap_syntax::SyntaxNode) -> bool {
    use ra_ap_syntax::{AstNode, ast, ast::HasName};
    let Some(name) = ast::AnyHasName::cast(node.clone()).and_then(|item| item.name()) else {
        return false;
    };
    let Some(scope) = node.parent() else {
        return false;
    };
    let spelling = name.text();
    let spelling = spelling.trim_start_matches("r#");
    if scope
        .children()
        .filter_map(ast::AnyHasName::cast)
        .filter_map(|item| item.name())
        .filter(|name| name.text().trim_start_matches("r#") == spelling)
        .count()
        != 1
    {
        return false;
    }
    scope.children().all(|item| {
        if ast::ExternCrate::can_cast(item.kind()) {
            return false;
        }
        let Some(item) = ast::Use::cast(item) else {
            return true;
        };
        let Some(tree) = item.use_tree() else {
            return false;
        };
        let tree = tree.syntax().text().to_string();
        if !tree.is_ascii() {
            return false;
        }
        let imports = super::reveal::flattened_use_paths(&format!("use {tree};"));
        !imports.is_empty()
            && imports.iter().all(|import| {
                let last = import.path.rsplit("::").next().unwrap_or("");
                !matches!(last, "*" | "self")
                    && import
                        .alias
                        .as_deref()
                        .unwrap_or(last)
                        .trim_start_matches("r#")
                        != spelling
            })
    })
}

impl OwnerCallIdentity {
    pub(super) fn binds_inherent_entry_type(&self, test: &TestSummary, index: &RustIndex) -> bool {
        use ra_ap_syntax::{AstNode, ast, ast::HasName};
        let Some(facts) = index.files().get(&test.file) else {
            return false;
        };
        if source_may_splice_items(&facts.source, true) {
            return false;
        }
        let context = self.test_scope(test, index);
        let Some(scopes) = context.scopes.as_deref() else {
            return false;
        };
        let Some(snapshot) = index.source_syntax.get(index, &test.file) else {
            return false;
        };
        let Some(tree) = snapshot.tree() else {
            return false;
        };
        // Imported traits can beat the inherent method during receiver
        // candidate lookup. In particular, `as _` imports are not recorded
        // in NameScopes but still put a trait in scope. Keep this new route
        // to explicit, unrenamed imports of directly declared data types in
        // the owner's module; unresolved trait/import dispatch grants no reach.
        if !entry_attributes_preserve_items(tree.syntax())
            || tree.syntax().descendants().any(|node| {
                ast::Trait::can_cast(node.kind())
                    || ast::UseTree::cast(node).is_some_and(|item| item.rename().is_some())
            })
        {
            return false;
        }
        let Some(owner_snapshot) = index.source_syntax.get(index, &self.owner_file) else {
            return false;
        };
        let Some(owner_tree) = owner_snapshot.tree() else {
            return false;
        };
        let Some(owner_module) = self.definitions.first().and_then(Option::as_ref) else {
            return false;
        };
        let Some(file_module) = file_module_segments_in(index, &self.owner_file) else {
            return false;
        };
        let data_types: BTreeSet<Vec<String>> = owner_tree
            .syntax()
            .descendants()
            .filter(|node| {
                ast::Struct::can_cast(node.kind())
                    || ast::Enum::can_cast(node.kind())
                    || ast::Union::can_cast(node.kind())
            })
            .filter_map(|node| {
                if !entry_data_declaration_is_unambiguous(&node)
                    || node
                        .ancestors()
                        .any(|ancestor| ast::BlockExpr::can_cast(ancestor.kind()))
                {
                    return None;
                }
                let name = ast::AnyHasName::cast(node.clone())?.name()?;
                let mut inline: Vec<String> = node
                    .ancestors()
                    .filter_map(ast::Module::cast)
                    .filter_map(|item| item.name().map(|name| name.text().to_string()))
                    .collect();
                inline.reverse();
                let mut path = join(&file_module, &inline);
                if &path != owner_module {
                    return None;
                }
                path.push(name.text().trim_start_matches("r#").to_string());
                Some(path)
            })
            .collect();
        for scope in &scopes.scopes {
            if !scope.globs.is_empty() || scope.block_globs || !scope.block_bindings.is_empty() {
                return false;
            }
            let base = context
                .file_segments
                .as_deref()
                .map(|file| join(file, &scope.modules));
            for import in &scope.imports {
                let UseBinding::Path(path) = &import.binding else {
                    return false;
                };
                if use_target(path, base.as_deref(), scope, &context.crate_names)
                    .is_none_or(|resolved| !data_types.contains(&resolved))
                {
                    return false;
                }
            }
        }
        if context.crate_names.names.iter().any(|name| {
            scopes
                .scopes
                .iter()
                .any(|scope| crate_name_rebound(scope, name))
        }) {
            return false;
        }
        self.target_of(&self.resolve_bare(
            context.file_segments.as_deref(),
            scopes,
            &context.crate_names,
        )) == CallTarget::Owner
    }
}

/// The module path of a root-package library item that an integration test
/// may spell as `<lib>::<module>::..::item` (#8999): `definition_module_path`
/// when each module segment is declared exactly once across the package's
/// `src/` files (so a binary that also declares the module, or neither
/// root, refuses) and no file of the root package carries a `#[path]` remap, which could move a
/// module file away from the layout the path is read from. A crate-root item
/// has the empty path and needs neither check.
pub(super) fn root_library_item_module_path(
    index: &RustIndex,
    function: &FunctionSummary,
) -> Option<Vec<String>> {
    let module = definition_module_path(function)?;
    if module.is_empty() {
        return Some(module);
    }
    if package_remaps_module_paths(index, None)
        || module
            .iter()
            .any(|segment| module_declaration_is_ambiguous(index, segment, false))
    {
        return None;
    }
    Some(module)
}

/// Whether `source` may splice or generate items this scan does not read: it
/// does not parse cleanly, defines a macro, invokes an `include`-family macro
/// (however its tokens are spaced or commented) or invokes any macro in item
/// position (when `item_position_macros`). Read from the syntax tree, so `include /* c */ !(..)` counts.
pub(super) fn source_may_splice_items(source: &str, item_position_macros: bool) -> bool {
    use ra_ap_syntax::{AstNode, ast};
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(source) else {
        return true;
    };
    parse.tree().syntax().descendants().any(|node| {
        if ast::MacroRules::can_cast(node.kind()) || ast::MacroDef::can_cast(node.kind()) {
            return true;
        }
        let Some(call) = ast::MacroCall::cast(node) else {
            return false;
        };
        let include_like = call
            .path()
            .and_then(|path| path.segment())
            .and_then(|segment| segment.name_ref())
            .is_none_or(|name| name.text().trim_start_matches("r#").starts_with("include"));
        include_like
            || item_position_macros
                && call.syntax().parent().is_some_and(|parent| {
                    ast::SourceFile::can_cast(parent.kind())
                        || ast::ItemList::can_cast(parent.kind())
                        || ast::MacroItems::can_cast(parent.kind())
                })
    })
}

/// Whether every segment of the entry's definition module path is bound by
/// exactly one unconditional, un-remapped library declaration (binary roots are
/// ignored), so `<lib>::<path>` names the file the entry was read from.
pub(super) fn library_module_path_is_bound(
    index: &RustIndex,
    function: &FunctionSummary,
    module: &[String],
) -> bool {
    module
        .iter()
        .all(|segment| !module_declaration_is_ambiguous(index, segment, true))
        && library_declaration_chain_reaches_file(index, &function.file, false)
}

/// Whether a relative `self::`/`super::` import (`import_path`, unaliased) in a
/// unit test file under the root package's `src/` names `entry` (#9971). The
/// spelled path is resolved against the test file's module (read from the
/// layout) to an absolute module path, which must equal the entry's, and both
/// sides must be bound by the library's declaration chain from `src/lib.rs`:
/// the entry by [`library_module_path_is_bound`], the test file by an
/// unconditional, un-remapped chain whose only `cfg` is a bare
/// `#[cfg(test)]` on the test module's own out-of-line declaration, passing
/// through no inline module. Inside the test file, each `use` item that spells
/// the import is resolved from its own position: the inline modules around it
/// (`#[cfg(test)] mod tests { use super::entry; }` beside the entry, #10279)
/// extend the file's module before `self`/`super` apply, every such item
/// must resolve to the entry's module, and one must sit in the same inline
/// module as the test function (`test_name`, whose `fn` token is on
/// `test_line`). Fails closed (`false`) on anything
/// else: a `#[path]` anywhere in the package, a file outside the root
/// package's library, a function-local spelling, glob import, `cfg`-gated
/// `use` or item-position macro in the test file, or a path that goes through
/// `self`/`super`/`crate` again.
pub(super) fn unit_test_relative_import_names_entry(
    index: &RustIndex,
    test_file: &Path,
    test_name: &str,
    test_line: usize,
    import_path: &str,
    entry: &FunctionSummary,
) -> bool {
    use ra_ap_syntax::{AstNode, ast, ast::HasName};
    let segments: Vec<String> = import_path
        .split("::")
        .map(|segment| segment.strip_prefix("r#").unwrap_or(segment).to_string())
        .collect();
    let Some((last, path)) = segments.split_last() else {
        return false;
    };
    let (ups, rest) = match path.first().map(String::as_str) {
        Some("self") => (0, &path[1..]),
        Some("super") => {
            let ups = path
                .iter()
                .take_while(|segment| *segment == "super")
                .count();
            (ups, &path[ups..])
        }
        _ => return false,
    };
    if last != &entry.name {
        return false;
    }
    let normalized = super::related_tests::normalize_path(test_file);
    if package_key_in(index, test_file).is_some()
        || package_key_in(index, &entry.file).is_some()
        || super::related_tests::path_is_absolute_form(test_file)
        || under_tests_dir(test_file)
        || src_body(&normalized).is_none()
        || package_remaps_module_paths(index, None)
    {
        return false;
    }
    let library_root = |file: &Path| {
        super::owner_pin::target_root(file, index, &BTreeSet::new())
            .is_some_and(|root| root == Path::new("src/lib.rs"))
    };
    if !library_root(test_file) || !library_root(&entry.file) {
        return false;
    }
    let (Some(test_module), Some(entry_module)) = (
        file_module_segments(test_file),
        definition_module_path(entry),
    ) else {
        return false;
    };
    if rest
        .iter()
        .any(|segment| matches!(segment.as_str(), "self" | "super" | "crate"))
        || !library_module_path_is_bound(index, entry, &entry_module)
        || !library_declaration_chain_reaches_file(index, test_file, true)
    {
        return false;
    }
    let Some(facts) = index.files().get(test_file) else {
        return false;
    };
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(&facts.source) else {
        return false;
    };
    let tree = parse.tree();
    // Scope: a glob or a `cfg`-gated `use` may bind or unbind the name, and a
    // macro may splice items this scan does not read.
    if source_may_splice_items(&facts.source, true)
        || super::owner_pin::has_cfg_attr(&tree)
        || super::reveal::flattened_use_paths(&facts.source)
            .iter()
            .any(|import| import.path.ends_with('*'))
        || tree
            .syntax()
            .descendants()
            .filter_map(ast::Use::cast)
            .any(|use_item| super::owner_pin::has_cfg_attr(&use_item))
    {
        return false;
    }
    // The inline modules around `node`, outermost first; `None` inside a
    // function or block (a local scope this resolver does not read) or an
    // unnamed module.
    let inline_modules = |node: &ra_ap_syntax::SyntaxNode| -> Option<Vec<String>> {
        let mut inline: Vec<String> = Vec::new();
        for ancestor in node.ancestors().skip(1) {
            if ast::BlockExpr::can_cast(ancestor.kind()) || ast::Fn::can_cast(ancestor.kind()) {
                return None;
            }
            if let Some(module) = ast::Module::cast(ancestor) {
                let name = module.name()?;
                let text = name.text();
                inline.push(text.strip_prefix("r#").unwrap_or(text).to_string());
            }
        }
        inline.reverse();
        Some(inline)
    };
    // The inline-module scope the test function itself sits in: an import in
    // another inline module (a sibling `mod a { use super::entry; }`) does not
    // bind the test's bare call, so only items in the test's own scope count.
    // The test fn is found by name and by the line of its `fn` token (the
    // test producer's `start_line`), so attributes, a module header or other
    // items sharing that line do not pick another node. Anything but exactly
    // one match refuses.
    let line_of = |offset: ra_ap_syntax::TextSize| {
        facts
            .source
            .get(..usize::from(offset))
            .map(|before| 1 + before.bytes().filter(|byte| *byte == b'\n').count())
    };
    let mut test_fns = tree
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| {
            function.name().is_some_and(|name| name.text() == test_name)
                && function
                    .fn_token()
                    .is_some_and(|token| line_of(token.text_range().start()) == Some(test_line))
        });
    let (Some(test_fn), None) = (test_fns.next(), test_fns.next()) else {
        return false;
    };
    let Some(test_scope) = inline_modules(test_fn.syntax()) else {
        return false;
    };
    // Every `use` item that spells this import, resolved from where it sits:
    // the inline modules enclosing it extend the file's module (`super` in
    // `mod tests { .. }` is the file's own module), so `self`/`super` apply
    // to that scope. An item inside a function or block, or one whose scope
    // does not resolve to the entry's module, refuses; so does a file where
    // no such item shares the test's own scope.
    let mut in_test_scope = false;
    for use_item in tree.syntax().descendants().filter_map(ast::Use::cast) {
        // The use tree alone: the item's own attributes are not path text.
        let Some(use_tree) = use_item.use_tree() else {
            return false;
        };
        let spells_import =
            super::reveal::flattened_use_paths(&format!("use {};", use_tree.syntax().text()))
                .iter()
                .any(|flat| flat.alias.is_none() && flat.path == import_path);
        if !spells_import {
            continue;
        }
        let Some(inline) = inline_modules(use_item.syntax()) else {
            return false;
        };
        in_test_scope |= inline == test_scope;
        let mut scope = test_module.clone();
        scope.extend(inline);
        if ups > scope.len() {
            return false;
        }
        let resolved: Vec<String> = scope[..scope.len() - ups]
            .iter()
            .chain(rest)
            .cloned()
            .collect();
        if resolved != entry_module {
            return false;
        }
    }
    in_test_scope
}

/// Walk the declaration chain from `src/lib.rs`: each file-module segment of
/// `file` must be declared by exactly one out-of-line, unconditional,
/// un-remapped `mod <segment>;` at the top level of the previous file, with no
/// other module of that name there, and the declared module's file must be
/// the next link. The last link must be `file` itself, so a same-named inline
/// module, or a `#[path]` that sends the file to another name, never binds the
/// path to the indexed definition.
///
/// With `unit_test_module`, the last declaration (the test module itself) may
/// carry a bare `#[cfg(test)]` and no inline module may sit in the chain
/// (#9971); every other `cfg` still refuses.
fn library_declaration_chain_reaches_file(
    index: &RustIndex,
    file: &Path,
    unit_test_module: bool,
) -> bool {
    use ra_ap_syntax::{AstNode, ast, ast::HasModuleItem, ast::HasName};
    let Some(segments) = file_module_segments(file) else {
        return false;
    };
    let target = super::related_tests::normalize_path(file);
    let mut current = PathBuf::from("src/lib.rs");
    // Inline module names entered since `current` was loaded: they extend the
    // directory the next out-of-line declaration loads from.
    let mut inline_path: Vec<String> = Vec::new();
    let mut container: Option<Vec<ast::Item>> = None;
    for (position, segment) in segments.iter().enumerate() {
        if container.is_none() {
            let Some(facts) = index.files().get(&current) else {
                return false;
            };
            let Some(parse) = crate::analysis::syntax::parse_clean_source_file(&facts.source)
            else {
                return false;
            };
            container = Some(parse.tree().items().collect());
        }
        let items = container.take().unwrap_or_default();
        let same_named: Vec<ast::Module> = items
            .into_iter()
            .filter_map(|item| match item {
                ast::Item::Module(module)
                    if module
                        .name()
                        .is_some_and(|n| n.text().trim_start_matches("r#") == segment) =>
                {
                    Some(module)
                }
                _ => None,
            })
            .collect();
        let [declaration] = same_named.as_slice() else {
            return false;
        };
        let bare_cfg_test = unit_test_module
            && position + 1 == segments.len()
            && ast::HasAttrs::attrs(declaration)
                .filter(|attr| {
                    matches!(
                        attr.meta(),
                        Some(ast::Meta::CfgMeta(_) | ast::Meta::CfgAttrMeta(_))
                    )
                })
                .all(|attr| {
                    crate::analysis::cfg_predicates::attribute_is_plain_test_gate(
                        &attr.syntax().text().to_string(),
                    )
                });
        if (super::owner_pin::has_cfg_attr(declaration) && !bare_cfg_test)
            || ast::HasAttrs::attrs(declaration)
                .any(|attr| has_path_attribute(&attr.syntax().text().to_string()))
        {
            return false;
        }
        if let Some(items) = declaration.item_list() {
            if unit_test_module || super::owner_pin::has_cfg_attr(&items) {
                return false;
            }
            inline_path.push(segment.clone());
            container = Some(items.items().collect());
            continue;
        }
        let normalized = super::related_tests::normalize_path(&current);
        let mut directory = match normalized.rsplit_once('/') {
            Some((directory, name)) if name == "lib.rs" || name == "mod.rs" => {
                directory.to_string()
            }
            Some((directory, name)) => {
                format!("{directory}/{}", name.trim_end_matches(".rs"))
            }
            None => return false,
        };
        for inline in inline_path.drain(..) {
            directory = format!("{directory}/{inline}");
        }
        let flat = PathBuf::from(format!("{directory}/{segment}.rs"));
        let nested = PathBuf::from(format!("{directory}/{segment}/mod.rs"));
        current = match (
            index.files().get(&flat).is_some(),
            index.files().get(&nested).is_some(),
        ) {
            (true, false) => flat,
            (false, true) => nested,
            _ => return false,
        };
    }
    inline_path.is_empty() && super::related_tests::normalize_path(&current) == target
}

/// Whether the root package's `src/` files declare `mod <segment>` other than
/// exactly once, declare it (or an enclosing inline module, or the item's own
/// file) under a `cfg`/`cfg_attr`, or may splice unread items (macros,
/// `include!`). Read from parsed module items, so an attribute hidden from a
/// text scan by a comment or string is still seen; an unparsable file
/// refuses.
fn module_declaration_is_ambiguous(index: &RustIndex, segment: &str, library_only: bool) -> bool {
    use ra_ap_syntax::{AstNode, ast, ast::HasName};
    let mut declarations = 0usize;
    for (path, facts) in index.files().iter() {
        if package_key_in(index, path).is_some() || under_tests_dir(path) {
            continue;
        }
        // The library-only form (an imported entry) ignores binary roots: a
        // binary that also declares the module does not rebind the library's.
        let normalized = super::related_tests::normalize_path(path);
        let body = src_body(&normalized);
        if library_only && (body == Some("main.rs") || body.is_some_and(|b| b.starts_with("bin/")))
        {
            continue;
        }
        if source_may_splice_items(&facts.source, true) {
            return true;
        }
        let Some(parse) = crate::analysis::syntax::parse_clean_source_file(&facts.source) else {
            return true;
        };
        let is_lib_root = src_body(&super::related_tests::normalize_path(path)) == Some("lib.rs");
        if !is_lib_root && super::owner_pin::has_cfg_attr(&parse.tree()) {
            return true;
        }
        for module in parse
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::Module::cast)
        {
            let named = module
                .name()
                .is_some_and(|name| name.text().trim_start_matches("r#") == segment);
            if !named {
                continue;
            }
            declarations += 1;
            // A `#[path]` on the declaration binds the module to another file.
            if library_only
                && ast::HasAttrs::attrs(&module)
                    .any(|attr| has_path_attribute(&attr.syntax().text().to_string()))
            {
                return true;
            }
            let gated = |module: &ast::Module| {
                super::owner_pin::has_cfg_attr(module)
                    || module
                        .item_list()
                        .is_some_and(|items| super::owner_pin::has_cfg_attr(&items))
            };
            if gated(&module)
                || module
                    .syntax()
                    .ancestors()
                    .skip(1)
                    .filter_map(ast::Module::cast)
                    .any(|a| gated(&a))
            {
                return true;
            }
        }
    }
    declarations != 1
}

/// The package a file belongs to. A relative path keeps
/// [`super::related_tests::package_prefix`] (`[<dirs>/]crates/<name>/`, the directory
/// above `src/` or `tests/`, or `None` for the root package). That leaves an
/// absolute path outside a `crates/` layout unscoped (#3235) and drops the
/// workspace directory from an absolute `crates/<name>/`, so two packages
/// under absolute roots could read as one (#7576). An absolute path is keyed
/// by the whole directory above its one `src/` or `tests/` component; a path
/// with several (an ancestor `/srv/src/`) cannot be split by its layout,
/// so it is keyed as its own package and never shares a crate with another
/// file.
fn package_key(path: &Path) -> Option<String> {
    if !super::related_tests::path_is_absolute_form(path) {
        return super::related_tests::package_prefix(path);
    }
    let normalized = super::related_tests::normalize_path(path);
    let markers: Vec<usize> = normalized
        .match_indices("/src/")
        .chain(normalized.match_indices("/tests/"))
        .map(|(at, _)| at)
        .collect();
    match markers.as_slice() {
        [at] => Some(format!("{}/", &normalized[..*at])),
        _ => Some(format!("{normalized}?")),
    }
}

/// The part of a normalized path below its last `src/` directory.
fn src_body(normalized: &str) -> Option<&str> {
    normalized
        .rfind("/src/")
        .map(|index| &normalized[index + "/src/".len()..])
        .or_else(|| normalized.strip_prefix("src/"))
}

/// Which crate of its package a file composes into.
#[derive(Clone, Debug, PartialEq, Eq)]
enum CrateClass {
    /// Outside `src/` and `tests/`.
    Outside,
    /// A `src/` module of a package with both `src/lib.rs` and
    /// `src/main.rs` whose crate the roots' `mod` declarations do not
    /// settle.
    Ambiguous,
    Crate(String),
}

/// The first module segments one crate root declares; `None` when unknown.
type DeclaredModules = Option<BTreeSet<String>>;

/// How the owner's package splits its `src/` modules between the library
/// and the `src/main.rs` binary (#7576). With only `src/lib.rs`, every
/// `src/` module outside `src/bin/` is the library's; with only
/// `src/main.rs`, the binary's. With both, a module belongs to the root
/// whose top-level `mod` declarations name its first segment; a module both
/// or neither root names, or any module when a root's scan is incomplete
/// (an item-position macro, `include!`, a parse error), is
/// [`CrateClass::Ambiguous`].
#[derive(Debug, Default)]
struct CrateLayout {
    package: Option<String>,
    /// The first module segments `src/lib.rs` and `src/main.rs` declare,
    /// when the package has both; `None` for a root this scan cannot read
    /// completely.
    roots: Option<(DeclaredModules, DeclaredModules)>,
    /// The package has `src/main.rs` and no `src/lib.rs`: every `src/`
    /// module outside `src/bin/` that compiles is the binary's.
    main_only: bool,
}

impl CrateLayout {
    fn new(index: &RustIndex, package: Option<&str>) -> Self {
        // The whole-index answers are memoized per index (one scan serves
        // every construction and every probe of the run; #7716).
        let shape = call_identity_shape(index, package);
        CrateLayout {
            package: package.map(str::to_string),
            roots: shape.layout.roots.clone(),
            main_only: shape.layout.main_only,
        }
    }

    fn classify(&self, index: &RustIndex, file: &Path) -> CrateClass {
        // A file a custom library root places is that library's module, even
        // outside `src/` (#14495); one whose crate is not established names
        // none.
        match custom_lib_root_reading(index, file) {
            CustomRootReading::Placed(_) => return CrateClass::Crate("lib".to_string()),
            CustomRootReading::Unplaced => return CrateClass::Ambiguous,
            CustomRootReading::NotBelowRoot => {}
        }
        let Some(shape) = crate_class(file) else {
            return CrateClass::Outside;
        };
        if self.main_only && shape == "lib" && package_key(file) == self.package {
            return CrateClass::Crate("main".to_string());
        }
        let Some((lib, main)) = &self.roots else {
            return CrateClass::Crate(shape);
        };
        let normalized = super::related_tests::normalize_path(file);
        if shape != "lib"
            || src_body(&normalized) == Some("lib.rs")
            || package_key(file) != self.package
        {
            return CrateClass::Crate(shape);
        }
        let Some(first) = file_module_segments(file).and_then(|segments| segments.first().cloned())
        else {
            return CrateClass::Ambiguous;
        };
        let names =
            |root: &Option<BTreeSet<String>>| root.as_ref().map(|names| names.contains(&first));
        match (names(lib), names(main)) {
            (Some(true), Some(false)) => CrateClass::Crate("lib".to_string()),
            (Some(false), Some(true)) => CrateClass::Crate("main".to_string()),
            _ => CrateClass::Ambiguous,
        }
    }

    /// The file's crate; `None` outside the layout or when ambiguous, so it
    /// never equals a placed owner's crate.
    fn class(&self, index: &RustIndex, file: &Path) -> Option<String> {
        match self.classify(index, file) {
            CrateClass::Crate(class) => Some(class),
            CrateClass::Outside | CrateClass::Ambiguous => None,
        }
    }
}

/// The first module segment of every module a crate root declares: `mod a;`
/// gives `a`, and so does `mod a { mod b; }`. `None` when the scan is
/// incomplete outside function bodies (an item-position macro, a parse
/// error) or the root `include!`s another file, which may declare more. A
/// body macro (`log::info!` in `fn main`) can only declare a module local
/// to its function, never a crate-level one, so it does not count.
fn declared_first_segments(source: &str) -> Option<BTreeSet<String>> {
    let scan = rust_module_tree_scan(source);
    if !scan.items_complete {
        return None;
    }
    let mut names = BTreeSet::new();
    for edge in scan.edges {
        match edge {
            RustModuleTreeEdge::Default { inline, name } => {
                names.insert(inline.into_iter().next().unwrap_or(name));
            }
            RustModuleTreeEdge::Path(_)
            | RustModuleTreeEdge::Include(_)
            | RustModuleTreeEdge::UnresolvedPath { .. } => return None,
        }
    }
    Some(names)
}

/// The crate a file composes into within its package, read from the
/// layout: `tests:<name>` for an integration test, `bin:<name>` for a
/// `src/bin` target, `main` for `src/main.rs`, and `lib` for every other
/// file under `src/`. `None` for a file outside both.
fn crate_class(file: &Path) -> Option<String> {
    let normalized = super::related_tests::normalize_path(file);
    if under_tests_dir(file) {
        let rest = normalized
            .rfind("/tests/")
            .map(|index| &normalized[index + "/tests/".len()..])
            .or_else(|| normalized.strip_prefix("tests/"))?;
        let first = rest.split('/').next()?;
        return Some(format!("tests:{}", first.trim_end_matches(".rs")));
    }
    let body = src_body(&normalized)?;
    if let Some(bin) = body.strip_prefix("bin/") {
        let first = bin.split('/').next()?;
        return Some(format!("bin:{}", first.trim_end_matches(".rs")));
    }
    Some(if body == "main.rs" { "main" } else { "lib" }.to_string())
}

/// The file sits under a `tests/` directory and no `src/` directory: an
/// integration-test crate.
pub(super) fn under_tests_dir(file: &Path) -> bool {
    let normalized = super::related_tests::normalize_path(file);
    !(normalized.contains("/src/") || normalized.starts_with("src/"))
        && super::super::rust_index::is_test_file(file)
}

/// An integration-test crate root: a file under `tests/` ([`under_tests_dir`]),
/// or the entry file of a `[[test]]` target whose manifest `path` puts it
/// outside both `tests/` and `src/` (`checks/score.rs`, #15332), declared by
/// the analysis root's own package (the one package whose path-shape key is
/// `None`, like the file's). Only the declared entry file itself is
/// admitted; a module it mounts keeps the path-shape reading. Without
/// manifest authority the answer is the path-shape one.
pub(super) fn integration_test_root(index: &RustIndex, file: &Path) -> bool {
    if under_tests_dir(file) {
        return true;
    }
    let normalized = super::related_tests::normalize_path(file);
    !(normalized.contains("/src/") || normalized.starts_with("src/"))
        && index
            .member_crates
            .is_declared_test_target_entry(file, true)
}

/// Module segments of a file below its crate root: `src/lib.rs` and
/// `src/main.rs` are the root, `src/a/mod.rs` and `src/a.rs` are `a`.
/// `None` for a file outside `src/` or `tests/`. A `#[path]` remap is not
/// read; [`OwnerCallIdentity::new`] switches the rule off for a package
/// that has one.
fn file_module_segments(file: &Path) -> Option<Vec<String>> {
    let normalized = super::related_tests::normalize_path(file);
    let (body, under_tests) = match normalized
        .rfind("/src/")
        .map(|index| &normalized[index + "/src/".len()..])
        .or_else(|| normalized.strip_prefix("src/"))
    {
        Some(body) => (body, false),
        None => (
            normalized
                .rfind("/tests/")
                .map(|index| &normalized[index + "/tests/".len()..])
                .or_else(|| normalized.strip_prefix("tests/"))?,
            true,
        ),
    };
    let body = body.strip_suffix(".rs")?;
    let mut segments: Vec<String> = body.split('/').map(str::to_string).collect();
    if !under_tests && segments.first().is_some_and(|first| first == "bin") {
        // `src/bin/x.rs` is its own crate root, and so is `src/bin/x/main.rs`;
        // `src/bin/x/y/mod.rs` is that crate's module `y`.
        segments.drain(..2.min(segments.len()));
        if segments.len() == 1 && segments[0] == "main" {
            segments.clear();
        }
        if segments.last().is_some_and(|last| last == "mod") {
            segments.pop();
        }
        return Some(segments);
    }
    if under_tests {
        // `tests/x.rs` is an integration-test crate root, `tests/x/y.rs`
        // its module `y`, and `tests/common/mod.rs` a module `common`.
        if segments.len() == 1 {
            return Some(Vec::new());
        }
        if segments.last().is_some_and(|last| last != "mod") {
            segments.remove(0);
        }
    }
    match segments.last().map(String::as_str) {
        Some("mod") => {
            segments.pop();
        }
        Some("lib" | "main") if segments.len() == 1 && !under_tests => {
            segments.pop();
        }
        _ => {}
    }
    Some(segments)
}

/// The spelled module path of every call of `name` in `body`: `Some([])`
/// for a bare call, `Some([a, b])` for `a::b::name(..)`, `None` for a
/// qualifier this scan cannot read (`<T as Tr>::name`, a generic segment).
/// Method calls (`x.name(..)`) and the `fn name` definition are skipped.
fn call_qualifiers(body: &str, name: &str) -> Vec<Option<Vec<String>>> {
    call_sites(body, name, false)
        .into_iter()
        .map(|(qualifier, _)| qualifier)
        .collect()
}

/// [`call_qualifiers`] with each site's method-call flag, optionally counting
/// method calls (`x.name(..)`, an empty qualifier) as sites.
fn call_sites(body: &str, name: &str, with_methods: bool) -> Vec<(Option<Vec<String>>, bool)> {
    call_site_offsets(body, name, with_methods)
        .into_iter()
        .map(|(qualifier, is_method, _)| (qualifier, is_method))
        .collect()
}

/// [`call_sites`] with each site's byte offset of the name in `body`.
fn call_site_offsets(
    body: &str,
    name: &str,
    with_methods: bool,
) -> Vec<(Option<Vec<String>>, bool, usize)> {
    let masked = mask_comments_and_strings(body);
    let mut calls = Vec::new();
    for (start, _) in masked.match_indices(name) {
        let end = start + name.len();
        if ident_char_before(&masked, start) {
            continue;
        }
        if ident_char_at(&masked, end) {
            continue;
        }
        let tail = masked[end..].trim_start();
        if !(tail.starts_with('(') || tail.starts_with("::<")) {
            continue;
        }
        let head = masked[..start].trim_end();
        if head.ends_with('.') && !head.ends_with("..") {
            if with_methods {
                calls.push((Some(Vec::new()), true, start));
            }
            continue;
        }
        if head_word(head) == "fn" {
            continue;
        }
        calls.push((qualifier_before(head), false, start));
    }
    calls
}

/// Byte ranges of `body` inside a `stringify!` token tree, whose tokens are
/// never evaluated (#15278). `body` is read with comments and strings masked,
/// so a delimiter inside either does not end the range; an unclosed tree runs
/// to the end of `body`.
fn stringify_ranges(body: &str) -> Vec<std::ops::Range<usize>> {
    let masked = mask_comments_and_strings(body);
    let bytes = masked.as_bytes();
    let mut ranges = Vec::new();
    for (start, _) in masked.match_indices("stringify") {
        if ident_char_before(&masked, start) {
            continue;
        }
        let rest = &masked[start + "stringify".len()..];
        let Some(after_bang) = rest.trim_start().strip_prefix('!') else {
            continue;
        };
        let open_at = masked.len() - after_bang.trim_start().len();
        if !matches!(bytes.get(open_at), Some(b'(' | b'[' | b'{')) {
            continue;
        }
        let mut depth = 0usize;
        let mut end = masked.len();
        for (offset, byte) in bytes.iter().enumerate().skip(open_at) {
            match byte {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        end = offset + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        ranges.push(open_at..end);
    }
    ranges
}

/// Whether a call of this name may have the function's container kind (#12234).
/// This only separates bare calls from receiver calls. A qualified or unread
/// path may be a free call or UFCS, and an unknown container stays uncertain.
/// Matching shape does not resolve the receiver or grant owner-call credit.
pub(super) fn text_may_call_function_kind(text: &str, function: &FunctionSummary) -> bool {
    call_sites(text, &function.name, true)
        .into_iter()
        .any(|(qualifier, is_method)| match qualifier {
            Some(segments) if segments.is_empty() => match function.item.container {
                FunctionContainer::Free | FunctionContainer::Local => !is_method,
                FunctionContainer::Inherent { .. }
                | FunctionContainer::TraitImpl { .. }
                | FunctionContainer::Trait { .. } => is_method,
                FunctionContainer::Unknown => true,
            },
            _ => true,
        })
}

/// `module` without its leading crate segment when that segment names the
/// owner's crate from `test` (mirrors `qualified_call_names_owner`): `crate`
/// only from a non-`tests`, same-package, same-crate-target file, else one of
/// the owner crate's import names. `None` when it does not (fail closed).
fn anchored_rest<'a>(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
    module: &'a [String],
) -> Option<&'a [String]> {
    let owner_package = package_key_in(index, &owner.file);
    let layout = CrateLayout::new(index, owner_package.as_deref());
    let CrateClass::Crate(owner_crate) = layout.classify(index, &owner.file) else {
        return None;
    };
    let (first, rest) = module.split_first()?;
    let anchored = if first == "crate" {
        package_key_in(index, &test.file) == owner_package
            && !under_tests_dir(&test.file)
            && !under_tests_dir(&owner.file)
            && layout.class(index, &test.file).as_deref() == Some(owner_crate.as_str())
    } else {
        own_crate_names_of(
            &owner.file,
            owner_package.as_deref(),
            Some(&owner_crate),
            test,
            index,
        )
        .contains(first)
    };
    anchored.then_some(rest)
}

/// Whether the test's file defines a rival `fn <owner name>` (any scope).
fn test_file_defines_fn(index: &RustIndex, test: &TestSummary, owner: &FunctionSummary) -> bool {
    index.files().get(&test.file).is_none_or(|facts| {
        let (name, masked) = (&owner.name, mask_comments_and_strings(&facts.source));
        let defs = masked
            .match_indices(name.as_str())
            .filter(|&(at, _)| {
                !ident_char_before(&masked, at)
                    && !ident_char_at(&masked, at + name.len())
                    && head_word(masked[..at].trim_end()) == "fn"
            })
            .count();
        // The owner's own definition is not a rival.
        defs > usize::from(test.file == owner.file)
    })
}

/// Whether `text` calls the owner: a bare call of a free function, a method
/// call of a method, or a qualified call whose qualifier settles on the owner.
/// Anything else, or an unreadable qualifier, does not count.
pub(in crate::analysis) fn text_calls_owner(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
    text: &str,
) -> bool {
    call_sites(text, &owner.name, true)
        .into_iter()
        .any(|(qualifier, is_method)| match qualifier {
            None => false,
            // A method call reaches only a method, a bare call a free function.
            Some(segments) if segments.is_empty() => match owner.item.container {
                FunctionContainer::Inherent { .. }
                | FunctionContainer::TraitImpl { .. }
                | FunctionContainer::Trait { .. } => is_method,
                FunctionContainer::Free | FunctionContainer::Local => {
                    !is_method && !test_file_defines_fn(index, test, owner)
                }
                FunctionContainer::Unknown => false,
            },
            // A method is reached as `Type::name(..)` only through its own
            // self type; when another type of that name defines a method of
            // that name, the module path must also resolve to the owner.
            Some(segments) if owner.item.container != FunctionContainer::Free => {
                match (&owner.impl_context, segments.last()) {
                    (FunctionImplContext::Impl { self_type }, Some(last)) if self_type == last => {
                        let rival = index.functions().iter().any(|other| {
                            other.name == owner.name
                                && other.id != owner.id
                                && matches!(&other.impl_context,
                                    FunctionImplContext::Impl { self_type: own } if own == self_type)
                        });
                        let module = &segments[..segments.len() - 1];
                        !rival
                            || (!module.is_empty()
                                && module_path_of(owner, true).is_some_and(|path| {
                                    anchored_rest(index, owner, test, module) == Some(&path[..])
                                }))
                    }
                    _ => false,
                }
            }
            Some(segments) => qualified_call_names_owner(index, owner, test, &segments),
        })
}

/// Like [`text_calls_owner`], but resolves bare production calls through
/// [`OwnerCallIdentity`] instead of the test-specific rival heuristic (#6621).
pub(in crate::analysis) fn production_text_calls_owner(
    index: &RustIndex,
    owner: &FunctionSummary,
    caller: &FunctionSummary,
) -> bool {
    let test = TestSummary {
        name: caller.name.clone(),
        file: caller.file.clone(),
        start_line: caller.start_line,
        end_line: caller.end_line,
        body: caller.body.clone(),
        calls: caller.calls.clone(),
        assertions: Vec::new(),
        literals: caller.literals.clone(),
        attrs: caller.attrs.clone(),
        nested_fn_names: caller.nested_fn_names.clone(),
        let_bindings: caller.let_bindings.clone(),
        generated: None,
    };
    let text = caller.body.as_ref();
    if let Some(identity) = shared_owner_call_identity(index, owner) {
        return call_sites(text, &owner.name, true)
            .into_iter()
            .any(|(qualifier, is_method)| match qualifier {
                None => false,
                Some(segments) if segments.is_empty() => match owner.item.container {
                    FunctionContainer::Inherent { .. }
                    | FunctionContainer::TraitImpl { .. }
                    | FunctionContainer::Trait { .. } => {
                        is_method && identity.resolve_call(&test, index, &[]) == CallTarget::Owner
                    }
                    FunctionContainer::Free | FunctionContainer::Local => {
                        !is_method && identity.resolve_call(&test, index, &[]) == CallTarget::Owner
                    }
                    FunctionContainer::Unknown => false,
                },
                Some(segments) => match owner.item.container {
                    FunctionContainer::Inherent { .. }
                    | FunctionContainer::TraitImpl { .. }
                    | FunctionContainer::Trait { .. } => {
                        is_method
                            && identity.resolve_call(&test, index, &segments) == CallTarget::Owner
                    }
                    _ => identity.resolve_call(&test, index, &segments) == CallTarget::Owner,
                },
            });
    }
    text_calls_owner(index, owner, &test, text)
}

/// Memo key for [`member_reexports`].
type MemberReexportKey = (PathBuf, Option<Vec<String>>, String, PathBuf, bool);

/// The re-exports of the owner through the library roots of other workspace
/// members that `test`'s crate imports (#15911). Empty unless the owner's
/// crate root and the library inventory are established; each member must
/// depend on the owner's library through exactly one `[dependencies]` name.
fn member_reexports(
    index: &RustIndex,
    owner_file: &Path,
    owner_module: Option<&[String]>,
    owner_name: &str,
    test: &TestSummary,
) -> Arc<MemberReexports> {
    let key: MemberReexportKey = (
        owner_file.to_path_buf(),
        owner_module.map(<[String]>::to_vec),
        owner_name.to_string(),
        test.file.parent().unwrap_or(Path::new("")).to_path_buf(),
        integration_test_root(index, &test.file),
    );
    let memo = &index.call_identity_memos.member_reexports;
    if let Some(known) = memo.lock().ok().and_then(|memo| memo.get(&key).cloned()) {
        return known;
    }
    let found = Arc::new(
        read_member_reexports(index, owner_file, owner_module, owner_name, test)
            .unwrap_or_default(),
    );
    if let Ok(mut memo) = memo.lock() {
        memo.insert(key, Arc::clone(&found));
    }
    found
}

fn read_member_reexports(
    index: &RustIndex,
    owner_file: &Path,
    owner_module: Option<&[String]>,
    owner_name: &str,
    test: &TestSummary,
) -> Option<MemberReexports> {
    let owner_root = super::owner_pin::target_root(owner_file, index, &BTreeSet::new())?;
    let test_package = package_key_in(index, &test.file);
    let unit_test = !integration_test_root(index, &test.file);
    let name = owner_name.trim_start_matches("r#");
    let mut found = MemberReexports {
        owner_module: owner_module.map(<[String]>::to_vec),
        ..MemberReexports::default()
    };
    for library in index.member_crates.library_root_files()? {
        if library == owner_root {
            continue;
        }
        // A unit test composed into the member's own library cannot name
        // that library by its crate name.
        if unit_test && package_key_in(index, &library) == test_package {
            continue;
        }
        let Some(owner_as) = index
            .member_crates
            .library_dependency_name(&library, &owner_root)
        else {
            continue;
        };
        let members = index.member_crates.import_names(&test.file, &library);
        if members.is_empty() {
            continue;
        }
        let Some(root) = index.files().get(&library) else {
            continue;
        };
        let Some(exports) = root_reexports(&root.data().source, &owner_as, name) else {
            continue;
        };
        for member in members {
            for binder in &exports.crate_binders {
                found.crates.push(vec![member.clone(), binder.clone()]);
            }
            if let Some(module) = exports
                .item_module
                .as_deref()
                .filter(|module| Some(*module) == owner_module)
            {
                found.items.push((member, module.to_vec()));
            }
        }
    }
    Some(found)
}

/// What one library root re-exports of the crate it names `owner_as`.
struct RootReexports {
    /// Names the root binds to the crate itself: `pub use owner_as;` or
    /// `pub use owner_as as name;`.
    crate_binders: Vec<String>,
    /// The module of `pub use owner_as::module::name;`, when that is the one
    /// `use` in the root binding `name`.
    item_module: Option<Vec<String>>,
}

/// The top-level `pub use` re-exports in a library root's `source` of the
/// dependency it spells `owner_as`. `None` when the root cannot be read this
/// narrowly: it does not parse cleanly, holds a glob `use` (which may bring
/// a module of the dependency's name into scope) or an `extern crate` item,
/// or declares a module or imports another item under `owner_as`. A binder
/// counts only when it is the single `use` leaf of its name, plainly `pub`,
/// unconditional and not `::`-anchored; an item leaf must also be unrenamed.
fn root_reexports(source: &str, owner_as: &str, name: &str) -> Option<RootReexports> {
    use ra_ap_syntax::AstNode;
    use ra_ap_syntax::ast;
    use ra_ap_syntax::ast::{HasModuleItem, HasName, HasVisibility};
    let parse = crate::analysis::syntax::parse_clean_source_file(source)?;
    let tree = parse.tree();
    // (bound name, path, renamed, exported unconditionally)
    let mut leaves: Vec<(String, Vec<String>, bool, bool)> = Vec::new();
    for item in tree.items() {
        match item {
            ast::Item::ExternCrate(_) => return None,
            ast::Item::Module(module)
                if module
                    .name()
                    .is_some_and(|module| module.text().trim_start_matches("r#") == owner_as) =>
            {
                return None;
            }
            ast::Item::Use(use_item) => {
                let public = use_item
                    .visibility()
                    .is_some_and(|visibility| visibility.syntax().text() == "pub");
                let exported = public && !super::owner_pin::has_cfg_attr(&use_item);
                let mut expanded = Vec::new();
                expand_use_tree(&use_item.use_tree()?, &[], false, &mut expanded);
                for (path, alias, external) in expanded {
                    let last = path.last()?;
                    if last == "*" {
                        return None;
                    }
                    let bound = alias.clone().unwrap_or_else(|| last.clone());
                    leaves.push((bound, path, alias.is_some(), exported && !external));
                }
            }
            _ => {}
        }
    }
    let sole = |bound: &str| {
        let mut binders = leaves.iter().filter(|leaf| leaf.0 == bound);
        binders.next().filter(|_| binders.next().is_none())
    };
    // `owner_as` must still name the dependency inside the root: its only
    // import there, if any, is the crate itself.
    if leaves
        .iter()
        .any(|(bound, path, ..)| bound == owner_as && path.as_slice() != [owner_as])
    {
        return None;
    }
    let crate_binders = leaves
        .iter()
        .filter(|(bound, path, _, exported)| {
            *exported && path.as_slice() == [owner_as] && sole(bound).is_some()
        })
        .map(|(bound, ..)| bound.clone())
        .collect();
    let item_module = sole(name).and_then(|(_, path, renamed, exported)| {
        let (first, rest) = path.split_first()?;
        let (last, module) = rest.split_last()?;
        (*exported && !renamed && first == owner_as && last == name).then(|| module.to_vec())
    });
    Some(RootReexports {
        crate_binders,
        item_module,
    })
}

/// [`OwnerCallIdentity::own_crate_names`] for an owner given by its file,
/// package and crate class.
fn own_crate_names_of(
    owner_file: &Path,
    owner_package: Option<&str>,
    owner_crate: Option<&str>,
    test: &TestSummary,
    index: &RustIndex,
) -> BTreeSet<String> {
    let test_package = package_key_in(index, &test.file);
    let same_package = test_package.as_deref() == owner_package;
    let mut names = BTreeSet::new();
    if same_package && !integration_test_root(index, &test.file) {
        return names;
    }
    // An integration test of the owner's own package names that package's
    // library through the package name itself, even when the owner's crate
    // root cannot be established (an out-of-line module inside an inline
    // ancestor has no single target root, yet `use package::...` names the
    // owner, #10046). Seed it so the package-name import never reads
    // foreign; sibling and dependency packages never take this branch.
    if same_package && let Some(package) = owner_package {
        names.insert(package.to_string());
    }
    // A root reached through a symlink is indexed where the link lands, which
    // no execution ancestry names; the manifests know it by the declared path
    // (#15909).
    let owner_root =
        super::owner_pin::target_root(owner_file, index, &BTreeSet::new()).or_else(|| {
            matches!(
                custom_lib_root_reading(index, owner_file),
                CustomRootReading::Placed(_)
            )
            .then(|| index.member_crates.custom_lib_path_root_of(owner_file))
            .flatten()
            .map(|custom| custom.declared_root)
        });
    let Some(owner_root) = owner_root else {
        // Without an established crate root the manifest-derived import
        // names are unavailable. Mirror the no-manifest-authority fallback
        // below so a crate-name import of the owner's own package never
        // reads foreign here either (#10046).
        if same_package && owner_package.is_none() {
            names.extend(index.package_names.iter().cloned());
        }
        // `owner_package` is a path prefix, not a crate identifier: read the
        // library's import names from the manifests through the package's
        // default library root, only for an owner classified into the
        // library (a binary's crate is never importable).
        if same_package
            && owner_crate == Some("lib")
            && let Some(prefix) = owner_package.filter(|prefix| prefix.ends_with('/'))
        {
            let lib_root = PathBuf::from(format!("{prefix}src/lib.rs"));
            names.extend(index.member_crates.import_names(&test.file, &lib_root));
        }
        return names;
    };
    // An integration test imports only the package's library, never a
    // binary's crate.
    if same_package && owner_package.is_none() && owner_crate == Some("lib") {
        names.extend(index.package_names.iter().cloned());
    }
    names.extend(index.member_crates.import_names(&test.file, &owner_root));
    names
}

/// Whether every captured free call of the owner's name resolves to that
/// owner. Bare calls keep the name-only reading their consumers always had,
/// except where the call settles away from the owner: with same-named rivals
/// the spelled path must settle on the owner (any other answer declines, so
/// a rival-bound import lends no input, #10046); without rivals only a
/// settled-away reading declines, while an unsettled reading keeps the
/// historic admission (#9218) — the import names the owner closely enough
/// that no rival claims it. Declined calls supply no row; activation retains
/// the unresolved identity.
pub(in crate::analysis) fn qualified_owner_calls_resolve(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
    call_text: &str,
    call_line: usize,
) -> bool {
    if owner.item.container != FunctionContainer::Free {
        return true;
    }
    call_qualifiers(call_text, &owner.name)
        .into_iter()
        .all(|qualifier| match qualifier {
            None => false,
            Some(segments) if segments.is_empty() => {
                !bare_call_shadowed_by_local(index, owner, test, call_line)
                    && bare_owner_call_names_owner(index, owner, test, call_line)
            }
            Some(segments) if names_a_type(&segments) => true,
            Some(segments) => qualified_call_names_owner(index, owner, test, &segments),
        })
}

/// Whether a bare call of the owner's name at `call_line` is shadowed by a
/// local the owner-identity proof already excludes: a pattern binding in
/// scope (`let` bindings, parameters, closure parameters) or a test-local
/// shadow the scope scan cannot see (a macro-generated `let`, a nested
/// `fn`). A shadowed call is known not to be the owner, so it never lends a
/// boundary input; whether it withholds the inference is decided beside the
/// resolved rows ([`closure_shadowed_bare_call`]).
pub(super) fn bare_call_shadowed_by_local(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
    call_line: usize,
) -> bool {
    span_shadowed_by_local(index, owner, test, call_line)
        || super::helper_transfer::test_body_shadows_name(index, test, &owner.name, call_line)
}

/// Whether `owner`'s own scope scan sees a shadowing pattern binding at
/// `call_line`: closure parameters shadow only their own body, every other
/// binding shadows to the end of the enclosing function.
fn span_shadowed_by_local(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
    call_line: usize,
) -> bool {
    shared_solo_owner_call_identity(index, owner).is_some_and(|identity| {
        identity
            .test_scope(test, index)
            .scopes
            .as_ref()
            .is_some_and(|scopes| {
                scopes.scopes.iter().any(|scope| {
                    scope
                        .local_bindings
                        .get(owner.name.trim_start_matches("r#"))
                        .is_some_and(|sites| {
                            sites.iter().any(|site| {
                                site.line <= call_line
                                    && site.end_line.is_none_or(|end| call_line <= end)
                            })
                        })
                })
            })
    })
}

/// Whether a same-named call is a bare call shadowed inside a shadowing
/// closure body whose declared `fn`-pointer arity differs from the owner's:
/// such a call provably cannot be the owner, so it never withholds the
/// inference from the resolved rows (a shadowed call in one closure does not
/// veto the outer real calls). A shadowed call whose shape still fits the
/// owner (matching or undeclared arity) keeps withholding: with no trusted
/// row anywhere, its decline means the boundary was never observed on the
/// owner (#10046). Only closure parameters shadow this narrowly; every other
/// shadow still withholds, and qualified spellings are unaffected: a local
/// never shadows a qualified path.
pub(super) fn closure_shadowed_bare_call(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
    text: &str,
    call_line: usize,
) -> bool {
    let qualifiers = call_qualifiers(text, &owner.name);
    !qualifiers.is_empty()
        && qualifiers
            .iter()
            .all(|qualifier| matches!(qualifier, Some(segments) if segments.is_empty()))
        && closure_param_shadowed(index, owner, test, call_line)
}

/// Whether a bare call at `call_line` sits inside the body of a closure
/// whose parameter list binds the owner's name under a declared `fn`-pointer
/// type taking a different number of parameters than the owner takes: only
/// then is the shadowed call provably not the owner.
fn closure_param_shadowed(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
    call_line: usize,
) -> bool {
    let owner_arity = super::activation::function_parameters(owner).len();
    shared_solo_owner_call_identity(index, owner).is_some_and(|identity| {
        identity
            .test_scope(test, index)
            .scopes
            .as_ref()
            .is_some_and(|scopes| {
                scopes.scopes.iter().any(|scope| {
                    scope
                        .local_bindings
                        .get(owner.name.trim_start_matches("r#"))
                        .is_some_and(|sites| {
                            sites.iter().any(|site| {
                                site.end_line
                                    .is_some_and(|end| site.line <= call_line && call_line <= end)
                                    && site
                                        .closure_fn_arity
                                        .is_some_and(|arity| arity != owner_arity)
                            })
                        })
                })
            })
    })
}

/// Whether a bare call of the owner's name in `test` settles on the owner
/// through the shared identity authority, imports included (an integration
/// test's `use package::owner`). Only a settled `Owner` answers yes; an
/// unsettled or rival reading does not (#13700).
pub(in crate::analysis) fn bare_owner_call_settles_on_owner(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
) -> bool {
    if let Some(identity) = shared_owner_call_identity(index, owner) {
        return identity.resolve_call(test, index, &[]) == CallTarget::Owner;
    }
    shared_solo_owner_call_identity(index, owner).is_some_and(|identity| {
        let scope = identity.test_scope(test, index);
        identity.target_of(&identity.resolve_spelled(&[], &scope)) == CallTarget::Owner
    })
}

/// #15278: whether some call site of the owner's name in `test` settles on
/// the owner alone through the solo identity: a path spelled through a
/// crate name the test's package imports the owner's library by
/// (`wscore::discount(..)`), or an unshadowed bare call bound by an import
/// from it. Each site is resolved on its own: a spelling inside a comment,
/// a string or a `stringify!` token tree is not a site, and a bare call
/// shadowed at its line by a local binding (`let discount = |p| ..;`) is
/// refused. A call spelled through another crate (`pricing::discount(..)`)
/// or bound by an import from one settles elsewhere, and an unsettled
/// reading does not count. Only a free owner has such an identity.
pub(in crate::analysis) fn test_call_settles_on_owner(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
) -> bool {
    let Some(identity) = shared_solo_owner_call_identity(index, owner) else {
        return false;
    };
    let body: &str = &test.body;
    let quoted = stringify_ranges(body);
    call_site_offsets(body, &owner.name, false)
        .into_iter()
        .filter(|(_, _, at)| !quoted.iter().any(|range| range.contains(at)))
        .any(|(qualifier, _, at)| match qualifier {
            None => false,
            Some(segments) if segments.is_empty() => {
                let line = test.start_line + body[..at].matches('\n').count();
                !bare_call_shadowed_by_local(index, owner, test, line)
                    && identity.resolve_call(test, index, &[]) == CallTarget::Owner
            }
            Some(segments) => identity.resolve_call(test, index, &segments) == CallTarget::Owner,
        })
}

/// Whether `name`, read as the first segment of a path in a scope of
/// `scopes`, is a crate that holds no indexed function (#16078): `std`,
/// `core`, `alloc` or one of `dependencies`, with nothing in scope that may
/// rebind it. With `follow_use`, a `use` that binds `name` is read through
/// to its own first segment, one hop only. An explicit import shadows a
/// glob of its scope, and a module's `use super::*;` is answered by the
/// enclosing scope; any other glob may bind the name and fails open.
fn names_other_crate(
    name: &str,
    scopes: &NameScopes,
    dependencies: &crate::analysis::facts::member_crates::ForeignDependencies,
    follow_use: bool,
) -> bool {
    for (depth, scope) in scopes.scopes.iter().enumerate() {
        if scope.block_binds(name)
            || scope.defines.contains(name)
            || scope.child_modules.contains(name)
            || scope.local_bindings.contains_key(name)
        {
            return false;
        }
        let imports: Vec<&UseBinding> = scope.imports_of(name).collect();
        if !imports.is_empty() {
            return follow_use
                && imports.iter().all(|import| match import {
                    UseBinding::Path(path) => path.first().is_some_and(|first| {
                        path.len() > 1 && names_other_crate(first, scopes, dependencies, false)
                    }),
                    UseBinding::Renamed(_) | UseBinding::Opaque => false,
                });
        }
        // `use super::*;` brings in what the enclosing module binds, which
        // the next scope answers; any other glob may bind the name unseen.
        // The outermost scope is the file itself: its enclosing module sits
        // in another file, which no scope here answers.
        if !scope
            .globs
            .iter()
            .all(|glob| matches!(glob.as_deref(), Some([only]) if only == "super"))
            || (!scope.globs.is_empty() && (scope.fn_body || depth + 1 == scopes.scopes.len()))
        {
            return false;
        }
    }
    (matches!(name, "std" | "core" | "alloc") && !dependencies.declared.contains(name))
        || dependencies.foreign.contains(name)
}

/// #16078: whether every call site of the free owner's name in `test` names
/// a crate that holds no indexed function: `std`, `core`, `alloc`, or a
/// registry or git dependency of the test's package
/// ([`MemberCrates::foreign_dependency_names`]). A qualified site names it
/// through its first segment (`pricing::discount(..)`), directly or through
/// the one `use` that binds that segment (`use std::thread;` for
/// `thread::sleep(..)`); a bare site through the `use` that binds the name
/// (`use pricing::discount;`). Such a test runs another function, whatever
/// the owner is called.
///
/// Fail open, keeping the name-only reading: an unreadable qualifier or
/// scope, a segment a local item, a nested block or a glob may bind, a
/// renamed or unreadable import, a bare call no import binds, a mention of
/// the name that is not a read call site (a function reference, a method
/// call), and a test with no call site all answer `false`. A spelling inside `stringify!` is
/// not a site.
///
/// [`MemberCrates::foreign_dependency_names`]: crate::analysis::facts::MemberCrates::foreign_dependency_names
pub(super) fn test_calls_only_name_other_crates(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
) -> bool {
    if owner.item.container != FunctionContainer::Free {
        return false;
    }
    let body: &str = &test.body;
    let quoted = stringify_ranges(body);
    let read: Vec<(Option<Vec<String>>, usize)> = call_site_offsets(body, &owner.name, false)
        .into_iter()
        .filter(|(_, _, at)| !quoted.iter().any(|range| range.contains(at)))
        .map(|(qualifier, _, at)| (qualifier, at))
        .collect();
    if read.is_empty() {
        return false;
    }
    // A mention of the name that is not one of the read call sites (a
    // function reference `let f = wscore::discount;`, a method call, a
    // nested `use`) may be how the test runs the owner. The sites then do
    // not speak for the whole test, and it keeps the name-only reading.
    let masked = mask_comments_and_strings(body);
    let unread_mention = masked.match_indices(owner.name.as_str()).any(|(at, _)| {
        !ident_char_before(&masked, at)
            && !ident_char_at(&masked, at + owner.name.len())
            && !quoted.iter().any(|range| range.contains(&at))
            && !read.iter().any(|(_, site)| *site == at)
    });
    if unread_mention {
        return false;
    }
    let sites: Vec<Option<Vec<String>>> =
        read.into_iter().map(|(qualifier, _)| qualifier).collect();
    let scopes = index.proptest_name_scopes(test).or_else(|| {
        index
            .source_syntax
            .get(index, &test.file)
            .and_then(|syntax| syntax.name_scopes(test))
    });
    let Some(scopes) = scopes else {
        return false;
    };
    let dependencies = index.member_crates.foreign_dependency_names(&test.file);
    sites.iter().all(|site| match site.as_deref() {
        None => false,
        Some([]) => {
            // A bare call is what a `use` of the name binds; with no such
            // import the call keeps the name-only reading.
            scopes
                .scopes
                .iter()
                .any(|scope| scope.imports_of(&owner.name).next().is_some())
                && names_other_crate(&owner.name, &scopes, &dependencies, true)
        }
        Some([first, ..]) => names_other_crate(first, &scopes, &dependencies, true),
    })
}

/// Whether a bare call of the owner's name may supply a boundary input.
/// With same-named rivals the call must settle on the owner; without rivals
/// only a settled-away (`Other`) reading declines, while an unsettled
/// reading keeps the name-only admission — an absolute import, a crate-name
/// prefix from another target of the same package, or any other spelling the
/// resolver cannot place still names the owner when no rival claims it. That
/// admission stops at a foreign-bound import (a sibling, dependency or
/// otherwise unplaceable first segment never lends owner rows, #9218) and
/// at a shadowing `let` the scope scan cannot see (which declines exactly as
/// its hand-written twin does, so the two read alike). Shadowed calls never
/// reach this check otherwise: the caller withholds them first.
/// [`bare_call_shadowed_by_local`].
fn bare_owner_call_names_owner(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
    call_line: usize,
) -> bool {
    if let Some(identity) = shared_owner_call_identity(index, owner) {
        return identity.resolve_call(test, index, &[]) == CallTarget::Owner;
    }
    if let Some(identity) = shared_solo_owner_call_identity(index, owner) {
        let scope = identity.test_scope(test, index);
        match identity.target_of(&identity.resolve_spelled(&[], &scope)) {
            CallTarget::Owner => true,
            CallTarget::Other => false,
            CallTarget::Unsettled => {
                !name_bound_outside_owner_crate(index, owner, test)
                    && !bare_name_renames_another_function(index, owner, test)
                    && !bare_name_renamed_in_nested_blocks(index, owner, test)
                    && !super::helper_transfer::test_body_shadows_name(
                        index,
                        test,
                        &owner.name,
                        call_line,
                    )
            }
        }
    } else {
        false
    }
}

/// Whether a free owner has no placeable call identity (a mixed index, a
/// `#[path]` remap or an unclassifiable layout): every bare call of its name
/// then declines, so absence of an owner row cannot establish a missing
/// boundary discriminator and the decline must read as unresolved (#10046).
pub(super) fn owner_call_identity_unplaceable(index: &RustIndex, owner: &FunctionSummary) -> bool {
    owner.item.container == FunctionContainer::Free
        && shared_solo_owner_call_identity(index, owner).is_none()
}

/// Whether the owner's bare name is bound outside the owner's own crate in
/// `test`: an explicit import from a sibling, dependency or otherwise
/// unplaceable first segment, or a same-file definition in a file outside
/// the owner's crate. Such a binding names another function, so it never
/// lends owner rows (#9218) and withholds even alone. An unbound,
/// glob-bound or internally bound name (`crate`/`self`/`super`, the owner's
/// own crate identifiers, or a module the test file declares itself) keeps
/// the historic admission; those spellings either resolve or fail closed
/// elsewhere.
pub(super) fn name_bound_outside_owner_crate(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
) -> bool {
    let Some(identity) = shared_solo_owner_call_identity(index, owner) else {
        return false;
    };
    let scope = identity.test_scope(test, index);
    let owner_package = package_key_in(index, &owner.file);
    let layout = CrateLayout::new(index, owner_package.as_deref());
    let owner_crate = match layout.classify(index, &owner.file) {
        CrateClass::Crate(name) => Some(name),
        _ => None,
    };
    let mut own = own_crate_names_of(
        &owner.file,
        owner_package.as_deref(),
        owner_crate.as_deref(),
        test,
        index,
    );
    if let Some(owner_root) =
        super::owner_pin::target_root(&owner.file, index, &std::collections::BTreeSet::new())
    {
        // An in-crate self-import (`use thr::thr`, the synthetic contrast
        // the rival pins use) still names the owner, although a test file
        // cannot name its own crate through the test-relative authority.
        own.extend(index.member_crates.import_names(&owner.file, &owner_root));
    }
    let Some(scopes) = scope.scopes.as_deref() else {
        return false;
    };
    // A same-file definition outside the owner's crate is a same-named item
    // of another crate, never the owner (#10046): a sibling-crate test file
    // defining its own `thr` cannot lend owner rows through a glob import.
    // In-crate and same-crate files keep their definitions: only the
    // resolver settles those. Only module-level scopes count: a function
    // body's `defines` mixes value and type namespaces (`type`, braced
    // `struct`, `trait`, `enum`, `mod` never shadow a bare value call), and
    // body-level value shadowing already reads through the shadow paths.
    if scope.file_segments.is_none()
        && scopes.scopes.iter().any(|scope| {
            !scope.fn_body && scope.defines.contains(owner.name.trim_start_matches("r#"))
        })
    {
        return true;
    }
    let in_owner_crate = scope.file_segments.is_some();
    let reexports = Arc::clone(&scope.crate_names.reexports);
    // Mirror `resolve_bare`: the nearest scope binding the name wins, and
    // only an explicit path it cannot place counts against admission.
    let Some(scope) = scopes.scopes.iter().find(|scope| {
        scope
            .imports_of(&owner.name)
            .any(|binding| !matches!(binding, UseBinding::Opaque))
    }) else {
        return false;
    };
    scope.imports_of(&owner.name).any(|binding| {
        let path = match binding {
            UseBinding::Path(path) | UseBinding::Renamed(path) => path,
            UseBinding::Opaque => return false,
        };
        // Another member's re-export of the owner, or of the owner's crate,
        // names the owner (#15911).
        if matches!(binding, UseBinding::Path(_))
            && path.split_last().is_some_and(|(_, module)| {
                reexports.import_names_owner(module, scope)
                    && !first_segment_rebound(scopes, module)
            })
        {
            return false;
        }
        path.first().is_some_and(|first| {
            // `crate::`/`self::` name the owner's modules only from a file
            // composed into the owner's own crate; from another crate (an
            // integration test, a binary) they bind that crate's items.
            let crate_relative = matches!(first.as_str(), "crate" | "self");
            if crate_relative && !in_owner_crate {
                if first == "self"
                    && super::owner_pin::integration_test_relative_import_delivers_entry(
                        index,
                        test,
                        &path.join("::"),
                        owner,
                    )
                {
                    return false;
                }
                return true;
            }
            first != "crate"
                && first != "self"
                && first != "super"
                && !own
                    .iter()
                    .any(|name| name == first || name.replace('-', "_") == *first)
        })
    })
}

/// Whether the bare spelling of the owner's name around `test` is bound to
/// another function by a renaming import (`use super::other as discount;`
/// beside a changed `discount`, #14069). The nearest scope that binds the
/// name decides, walked as `resolve_bare` walks it: the test body first, then
/// each enclosing module while it globs its parent. Every binding of the name
/// in that scope must be a rename whose path places a differently named
/// module-level function of the owner's package: the module the path spells
/// holds that `fn`.
///
/// Fails open, keeping the prior reading: a rename of the owner itself, a
/// rename whose path places no such function (a module alias in the type
/// namespace beside a glob-imported owner, even when some unrelated function
/// shares the module's name; a dependency's item; a tuple-struct
/// constructor; a path the scope cannot place), a scope that also declares
/// the name, a nested-block binding, a function-body glob, and an owner with
/// no placeable call identity.
pub(super) fn bare_name_renames_another_function(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
) -> bool {
    if owner.item.container != FunctionContainer::Free {
        return false;
    }
    let name = owner.name.trim_start_matches("r#");
    // The relation asks this for every candidate test of every probe; a
    // renaming import must spell `as <name>` somewhere in the test's file,
    // so a file without that spelling is answered without reading scopes.
    let spells_rename = index.files().get(&test.file).is_some_and(|facts| {
        index
            .call_identity_memos
            .file_spellings(&test.file, &facts.source)
            .spells_rename_to(&facts.source, name)
    });
    if !spells_rename {
        return false;
    }
    let Some(identity) = shared_solo_owner_call_identity(index, owner) else {
        return false;
    };
    let test_scope = identity.test_scope(test, index);
    let Some(scopes) = test_scope.scopes.as_deref() else {
        return false;
    };
    let raw_name = format!("r#{name}");
    let owner_package = package_key_in(index, &owner.file);
    for scope in &scopes.scopes {
        if scope.block_binds(name) || scope.block_binds(&raw_name) {
            return false;
        }
        let imports: Vec<&UseBinding> = scope
            .imports_of(name)
            .chain(scope.imports_of(&raw_name))
            .collect();
        if !imports.is_empty() {
            let base = test_scope
                .file_segments
                .as_deref()
                .map(|file| join(file, &scope.modules));
            return !scope.defines.contains(name)
                && imports.into_iter().all(|binding| {
                    let UseBinding::Renamed(path) = binding else {
                        return false;
                    };
                    renamed_path_places_another_function(
                        index,
                        owner_package.as_deref(),
                        name,
                        path,
                        base.as_deref(),
                        scope,
                        &test_scope.crate_names,
                    )
                });
        }
        if scope.defines.contains(name) {
            return false;
        }
        if scope.fn_body {
            if !scope.globs.is_empty() {
                return false;
            }
            continue;
        }
        let follows_super = scope
            .globs
            .iter()
            .any(|glob| matches!(glob, Some(glob) if glob.len() == 1 && glob[0] == "super"));
        if !follows_super {
            return false;
        }
    }
    false
}

/// Whether `path`, imported under `name` by a renaming `use` read against
/// `scope` in module `base`, places a module-level function of the owner's
/// package with a different name: the module the path spells holds a free
/// `fn` of the path's last segment. A same-named function elsewhere says
/// nothing about a path that names a module, and a path the scope cannot
/// place answers no.
fn renamed_path_places_another_function(
    index: &RustIndex,
    owner_package: Option<&str>,
    name: &str,
    path: &[String],
    base: Option<&[String]>,
    scope: &NameScope,
    crate_names: &CrateNames,
) -> bool {
    let Some((last, module)) = path.split_last() else {
        return false;
    };
    let target = last.trim_start_matches("r#");
    if target == name || module.is_empty() {
        return false;
    }
    let Some(placed) = use_target(module, base, scope, crate_names) else {
        return false;
    };
    index.functions().iter().any(|function| {
        function.item.container == FunctionContainer::Free
            && function.name.trim_start_matches("r#") == target
            && package_key_in(index, &function.file).as_deref() == owner_package
            && definition_module_path_in(index, function).as_ref() == Some(&placed)
    })
}

/// Whether the package manifest confirms that `root`, which the module
/// chain's path shape already admits, is a Cargo target root: `src/lib.rs`
/// or `src/main.rs` as a default target root, a binary target root, or a
/// file directly under `tests/`, `benches/` or `examples/` that automatic
/// target discovery alone makes a root and no sibling root mounts. A synthetic index without manifest authority keeps the path
/// shape alone, as the other crate-identity checks do (#7097).
fn manifest_confirms_crate_root(index: &RustIndex, root: &Path) -> bool {
    let members = &index.member_crates;
    if !members.has_manifest_root() {
        return true;
    }
    let in_src = root
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|name| name == "src");
    if in_src && members.is_default_target_root_in_selected_epoch(root) {
        return true;
    }
    members.is_binary_target_root(root)
        || (members.auto_discovers_target_root(root) && !sibling_mounts_as_module(index, root))
}

/// Whether another indexed file in the root's directory may declare it as a
/// module: every file directly under `tests/` is a root of its own, and
/// `mod it;` in `tests/all.rs` mounts `tests/it.rs` beneath it, with any
/// textual macro `tests/all.rs` defines. An unparsed sibling that spells the
/// name counts too.
fn sibling_mounts_as_module(index: &RustIndex, root: &Path) -> bool {
    let (Some(directory), Some(stem)) = (root.parent(), root.file_stem().and_then(|s| s.to_str()))
    else {
        return true;
    };
    index.files().iter().any(|(path, facts)| {
        path != root
            && path.parent() == Some(directory)
            && facts.source.contains(stem.trim_start_matches("r#"))
            && index
                .source_syntax
                .get(index, path)
                .and_then(|snapshot| snapshot.tree())
                .is_none_or(|tree| crate::analysis::syntax::declares_module_named(&tree, stem))
    })
}

/// Whether any indexed file defines a `#[macro_export]` macro under a std
/// macro's name. Such a macro sits at its crate root, where a `super` glob
/// can import it from a file the module chain does not read, so the chain
/// is not trusted to settle which macro a test invokes.
fn crate_may_export_a_std_macro(index: &RustIndex) -> bool {
    let memos = &index.call_identity_memos;
    *memos.std_macro_export.get_or_init(|| {
        #[cfg(test)]
        memos
            .std_macro_export_scans
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        index.files().iter().any(|(path, facts)| {
            facts.source.contains("macro_export")
                && index
                    .source_syntax
                    .get(index, path)
                    .and_then(|snapshot| snapshot.tree())
                    .is_none_or(|tree| crate::analysis::syntax::file_exports_a_std_macro(&tree))
        })
    })
}

/// Whether every bare mention of the owner's name in `test` sits inside a
/// nested block whose own renaming `use` binds that name to another
/// function of the owner's package (`{ use super::other as discount;
/// assert!(discount(60)); }` beside a changed `discount`, #14069). The body
/// scope reads such a block binding as unsettled, so
/// `bare_name_renames_another_function` fails open there; this answers it
/// from the block positions. Each renamed path is placed against the
/// function-body scope and its module, as a block-level `use` resolves.
///
/// Fails open on a macro-generated test, an unparsed file, any mention
/// outside such a block, and any path the scope cannot place.
fn bare_name_renamed_in_nested_blocks(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
) -> bool {
    if owner.item.container != FunctionContainer::Free {
        return false;
    }
    let name = owner.name.trim_start_matches("r#");
    let spells_rename = index.files().get(&test.file).is_some_and(|facts| {
        index
            .call_identity_memos
            .file_spellings(&test.file, &facts.source)
            .spells_rename_to(&facts.source, name)
    });
    if !spells_rename {
        return false;
    }
    let Some(identity) = shared_solo_owner_call_identity(index, owner) else {
        return false;
    };
    let test_scope = identity.test_scope(test, index);
    let Some(body_scope) = test_scope
        .scopes
        .as_deref()
        .and_then(|scopes| scopes.scopes.first())
        .filter(|scope| scope.fn_body)
    else {
        return false;
    };
    let ancestors = macro_scope_ancestors(index, test);
    let Some(paths) = index
        .source_syntax
        .get(index, &test.file)
        .and_then(|snapshot| snapshot.nested_block_renames(test, ancestors.as_deref(), name))
    else {
        return false;
    };
    let base = test_scope
        .file_segments
        .as_deref()
        .map(|file| join(file, &body_scope.modules));
    let owner_package = package_key_in(index, &owner.file);
    !paths.is_empty()
        && paths.iter().all(|path| {
            renamed_path_places_another_function(
                index,
                owner_package.as_deref(),
                name,
                path,
                base.as_deref(),
                body_scope,
                &test_scope.crate_names,
            )
        })
}

/// The files of the modules enclosing `test`'s file, nearest first, up to
/// the crate root, for settling which macros reach its body; `None` when
/// that chain is not known or a crate file may export a macro under a std
/// macro's name.
fn macro_scope_ancestors(
    index: &RustIndex,
    test: &TestSummary,
) -> Option<Vec<ra_ap_syntax::ast::SourceFile>> {
    let tree_of = |path: &std::path::Path| index.source_syntax.get(index, path)?.tree();
    crate::analysis::syntax::enclosing_module_files(&test.file, tree_of, |root| {
        manifest_confirms_crate_root(index, root)
    })
    .filter(|_| !crate_may_export_a_std_macro(index))
}

/// Whether the module scope a bare call of the owner's name resolves in
/// can only bind that name through globs of the standard library (`use
/// std::cmp::*;` around a bare `max(..)` beside a changed crate-level `max`,
/// #14069). That module has no import or item of the name and does not glob
/// its parent, so nothing there names the owner: the call is the standard
/// function, or it does not compile.
///
/// Decided at the first module scope only, and only when a standard glob
/// was read on the way. A function-body scope is passed through when it
/// binds nothing by that name and holds no glob other than standard-library
/// ones (a body-level standard glob may not export the name at all, so it
/// never decides alone: the enclosing module must also offer no route to
/// the owner). Fails open on any
/// unreadable glob, a glob rooted anywhere else, a `std`/`core`/`alloc` name
/// the scope rebinds, and an owner with no placeable call identity.
pub(super) fn bare_name_bound_only_by_std_globs(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
) -> bool {
    if owner.item.container != FunctionContainer::Free {
        return false;
    }
    // `use std::cmp::{*};` spells the glob without `::*`, so the prefilter
    // reads a `*` and a standard root anywhere in the file.
    let spells_std_glob = index.files().get(&test.file).is_some_and(|facts| {
        index
            .call_identity_memos
            .file_spellings(&test.file, &facts.source)
            .spells_std_glob()
    });
    if !spells_std_glob {
        return false;
    }
    let Some(identity) = shared_solo_owner_call_identity(index, owner) else {
        return false;
    };
    let test_scope = identity.test_scope(test, index);
    let Some(scopes) = test_scope.scopes.as_deref() else {
        return false;
    };
    let name = owner.name.trim_start_matches("r#");
    let raw_name = format!("r#{name}");
    let binds = |scope: &NameScope| {
        scope.block_binds(name)
            || scope.block_binds(&raw_name)
            || scope.imports_of(name).next().is_some()
            || scope.imports_of(&raw_name).next().is_some()
            || scope.defines.contains(name)
            || scope.defines.contains(&raw_name)
            || scope.local_bindings.contains_key(name)
            || scope.local_bindings.contains_key(&raw_name)
    };
    // The lexical scopes a bare name in the test body can see: the body's
    // scopes out to, and including, the first module scope.
    let module_at = scopes.scopes.iter().position(|scope| !scope.fn_body);
    let Some(module_at) = module_at else {
        return false;
    };
    let visible = &scopes.scopes[..=module_at];
    // A glob's root resolves through every visible scope, so a rebinding in
    // the enclosing module (`use crate::facade as core;`) reaches a glob
    // written in the test body.
    let root_rebound = |root: &String| {
        visible.iter().any(|scope| {
            scope.child_modules.contains(root)
                || scope.imports_of(root).next().is_some()
                || scope.defines.contains(root.as_str())
        })
    };
    let std_globs_only = |scope: &NameScope| {
        scope.globs.iter().all(|glob| {
            glob.as_ref().is_some_and(|path| {
                path.first()
                    .is_some_and(|root| STD_ROOTS.contains(&root.as_str()) && !root_rebound(root))
            })
        })
    };
    if visible
        .iter()
        .any(|scope| binds(scope) || !std_globs_only(scope))
    {
        return false;
    }
    visible.iter().any(|scope| !scope.globs.is_empty())
}

/// Crate roots of the standard library, as a glob import spells them.
const STD_ROOTS: [&str; 3] = ["std", "core", "alloc"];

/// Whether `source` spells `as <name>` (or `as r#<name>`) at identifier
/// boundaries, or the name straight after a comment: the text every renaming
/// import of `name` contains. A cheap necessary condition only; comments,
/// strings and casts may also match.
fn source_spells_rename_to(source: &str, name: &str) -> bool {
    source.match_indices(name).any(|(start, _)| {
        if ident_char_at(source, start + name.len()) {
            return false;
        }
        let head = &source[..start];
        let head = head.strip_suffix("r#").unwrap_or(head);
        if head.chars().next_back().is_some_and(is_ident_char) {
            return false;
        }
        let before = head.trim_end();
        // A comment may sit between `as` and the name; answering yes there
        // only sends the question on to the parsed scopes.
        let after_comment = before.ends_with("*/")
            || before
                .rsplit('\n')
                .next()
                .is_some_and(|line| line.contains("//"));
        after_comment || (before.len() < head.len() && head_word(before) == "as")
    })
}

/// Whether every free-call spelling of the owner's name in `test` is bare
/// and that bare name is a renaming import of another function, or is bound
/// only by standard-library globs (#14069): the test then calls the other
/// function and never the owner. A qualified
/// spelling (`super::discount(..)`) or a value mention that may still reach
/// the owner keeps the prior relation.
pub(in crate::analysis) fn test_calls_only_a_renamed_other_function(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
) -> bool {
    // The binding checks come first: their text prefilters answer almost
    // every test without masking and scanning the body.
    if !bare_name_renames_another_function(index, owner, test)
        && !bare_name_bound_only_by_std_globs(index, owner, test)
        && !bare_name_renamed_in_nested_blocks(index, owner, test)
    {
        return false;
    }
    let qualifiers = call_qualifiers(&test.body, &owner.name);
    !qualifiers.is_empty()
        && qualifiers
            .iter()
            .all(|qualifier| matches!(qualifier, Some(segments) if segments.is_empty()))
        && value_mentions(&test.body, &owner.name)
            .iter()
            .all(|qualifier| matches!(qualifier, Some(segments) if segments.is_empty()))
}

/// #14552: whether every mention of the free owner's name in `test` is
/// bound by a local of the test body (`let dt = |x| x + 1;`, `let dt =
/// other;`, a closure parameter, a nested `fn dt`), so the test never calls
/// the owner. The parsed tree decides each mention block by block; anything
/// it cannot settle as a local (a qualified call, an import or glob in an
/// enclosing block, a mention before the binding or past its block, a
/// non-std macro) keeps the prior relation.
pub(in crate::analysis) fn test_calls_only_a_local_binding(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
) -> bool {
    if owner.item.container != FunctionContainer::Free {
        return false;
    }
    let name = owner.name.trim_start_matches("r#");
    if !spells_a_local_binder(&test.body, name) {
        return false;
    }
    // A generated test is read from its expanded body, so it reads as its
    // hand-written twin does; an expansion that declares its own items may
    // import the name and keeps the earlier reading.
    let generated_body = match test.generated.as_ref() {
        None => None,
        Some(origin) if origin.body_declares_items => return false,
        Some(_) => match index.source_syntax.parse_fragment(&test.body) {
            Some(parse) => Some(parse.tree()),
            None => return false,
        },
    };
    let ancestors = macro_scope_ancestors(index, test);
    index
        .source_syntax
        .get(index, &test.file)
        .is_some_and(|snapshot| {
            snapshot.every_mention_bound_locally(
                test,
                ancestors.as_deref(),
                generated_body.as_ref(),
                name,
            )
        })
}

/// Text prefilter for [`test_calls_only_a_local_binding`]: whether `body`
/// spells `name` where a binder may stand (after `let`, `mut`, `ref`, `fn`,
/// `|`, `,`, `(`, `{`, `[`, `&` or `:`, as in tuple, field, slice and
/// reference patterns), not
/// followed by a call or path. Most tests spell their owner only as a call
/// and stop here.
fn spells_a_local_binder(body: &str, name: &str) -> bool {
    let masked = mask_comments_and_strings(body);
    masked.match_indices(name).any(|(start, _)| {
        let end = start + name.len();
        if ident_char_before(&masked, start) || ident_char_at(&masked, end) {
            return false;
        }
        let before = &masked[..start];
        let head = before.strip_suffix("r#").unwrap_or(before).trim_end();
        if head_word(head) == "fn" {
            return true;
        }
        let tail = masked[end..].trim_start();
        let binder_head = matches!(head_word(head), "let" | "mut" | "ref")
            || head.ends_with(['|', ',', '(', '{', '[', '&', ':']);
        binder_head && !tail.starts_with('(') && !tail.starts_with("::")
    })
}

/// RIPR-SPEC-0186: a boundary oracle must observe the changed definition,
/// not merely another call with its name in a test that also reaches it.
/// Qualified calls use activation's existing identity authority. When the
/// index holds same-named rivals, bare calls must also resolve individually
/// (a test can import a rival while calling the owner by its qualified path).
/// Inherent calls retain their separate receiver admission.
pub(super) fn boundary_owner_calls_resolve(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
    text: &str,
    call_line: usize,
) -> bool {
    qualified_owner_calls_resolve(index, owner, test, text, call_line)
        && shared_owner_call_identity(index, owner).is_none_or(|identity| {
            call_qualifiers(text, &owner.name)
                .into_iter()
                .all(|qualifier| {
                    qualifier.is_some_and(|segments| {
                        names_a_type(&segments)
                            || identity.resolve_call(test, index, &segments) == CallTarget::Owner
                    })
                })
        })
}

/// Resolve a free call in rustdoc's separate example crate, including a
/// library-qualified call into an out-of-line module.
pub(super) fn doctest_calls_free_owner(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
    syntax: &super::owner_pin::OwnerPinSyntax,
) -> bool {
    let qualifiers = call_qualifiers(&test.body, &owner.name);
    let Some(path) = super::helper_transfer::public_path(index, owner) else {
        return false;
    };
    !qualifiers.is_empty()
        && qualifiers.into_iter().all(|qualifier| match qualifier {
            None => false,
            Some(segments) => match segments.split_first() {
                None => super::owner_pin::targeted_free_call_reaches_owner(
                    test, owner, None, index, syntax,
                ),
                Some((root, module)) => {
                    path.modules == module
                        && index
                            .member_crates
                            .import_names(&test.file, &path.root)
                            .contains(root)
                        && !super::owner_pin::test_crate_binds_root(test, root, index, syntax)
                }
            },
        })
}

/// Binding for new typed and receipt-backed property repository inputs. Reuse
/// the existing free-owner authority, including raw twins and crate-root shadows;
/// the general qualified-call resolver and its old consumers stay unchanged.
pub(in crate::analysis) fn bound_free_owner_calls(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
    call_text: &str,
    syntax: &super::owner_pin::OwnerPinSyntax,
) -> bool {
    let qualifiers = call_qualifiers(call_text, &owner.name);
    !qualifiers.is_empty()
        && qualifiers.into_iter().all(|qualifier| {
            qualifier.is_some_and(|segments| {
                let prefix = (!segments.is_empty()).then(|| segments.join("::"));
                super::owner_pin::targeted_free_call_reaches_owner(
                    test,
                    owner,
                    prefix.as_deref(),
                    index,
                    syntax,
                )
            })
        })
}

fn names_a_type(qualifier: &[String]) -> bool {
    qualifier.last().is_some_and(|last| {
        last.starts_with(|ch: char| ch.is_ascii_uppercase())
            || super::related_tests::is_primitive_type_qualifier(last)
    })
}

/// One `use` leaf: its full path (the last segment is a name or `*`) and
/// the name it is renamed to, if any, and whether its path is external.
type UseLeaf = (Vec<String>, Option<String>, bool);

/// Walk parsed groups, inheriting the path and external marker only into
/// their own descendants. Sibling leaves cannot change each other's origin.
fn expand_use_tree(
    tree: &ra_ap_syntax::ast::UseTree,
    prefix: &[String],
    external: bool,
    out: &mut Vec<UseLeaf>,
) {
    use ra_ap_syntax::ast::{HasGenericArgs, HasName};
    let mut segments = prefix.to_vec();
    let mut external = external;
    if let Some(path) = tree.path() {
        external |= path
            .first_segment()
            .is_some_and(|segment| segment.coloncolon_token().is_some());
        for segment in path.segments() {
            // Unreadable paths remain non-owning leaves, so an explicit
            // binding cannot disappear and accidentally expose an owner glob.
            external |= segment.generic_arg_list().is_some() || segment.type_anchor().is_some();
            if let Some(name) = segment.name_ref() {
                segments.push(name.text().to_string());
            } else {
                external = true;
            }
        }
    } else {
        external |= tree.coloncolon_token().is_some();
    }
    if let Some(list) = tree.use_tree_list() {
        for child in list.use_trees() {
            expand_use_tree(&child, &segments, external, out);
        }
        return;
    }
    if tree.star_token().is_some() {
        segments.push("*".to_string());
    }
    // Keep `as _` distinct from an unrenamed owner leaf.
    let renamed = tree.rename().map(|rename| {
        rename
            .name()
            .map_or_else(|| "_".to_string(), |name| name.text().to_string())
    });
    out.push((segments, renamed, external));
}

/// Whether `owner`'s crate re-exports it into the module `module`
/// (`pub use internal::inner;` in the crate root). Only the module's own
/// file in the owner's crate target counts (a `main.rs`, `src/bin` or
/// `tests` file is another crate), and only its top-level `pub use` items
/// (a `use` inside a nested module or function binds there, and resolves
/// against that scope). A leaf must not be renamed, must end in the owner's
/// name or `*`, and its path must resolve to the owner's own module:
/// `crate`/`self`/`super` against `module`, or a first segment that is a
/// module the file declares itself. A dependency's path, an undeclared
/// first segment or an unparseable file does not qualify.
fn module_reexports_owner(
    index: &RustIndex,
    owner: &FunctionSummary,
    owner_path: &[String],
    owner_crate: &str,
    module: &[String],
) -> bool {
    use ra_ap_syntax::ast;
    use ra_ap_syntax::ast::{HasModuleItem, HasName, HasVisibility};
    let owner_package = package_key_in(index, &owner.file);
    let layout = CrateLayout::new(index, owner_package.as_deref());
    index.files().iter().any(|(file, facts)| {
        if package_key_in(index, file) != owner_package
            || under_tests_dir(file)
            || layout.class(index, file).as_deref() != Some(owner_crate)
            || file_module_segments_in(index, file).is_none_or(|segments| segments != module)
        {
            return false;
        }
        let Some(parse) = crate::analysis::syntax::parse_clean_source_file(&facts.data().source)
        else {
            return false;
        };
        let tree = parse.tree();
        let declared: BTreeSet<String> = tree
            .items()
            .filter_map(|item| match item {
                ast::Item::Module(module) => module.name().map(|name| name.text().to_string()),
                _ => None,
            })
            .collect();
        // Every top-level `pub use` leaf that binds the owner's name, or a
        // glob that might: explicit leaves beat globs, so the answer is the
        // explicit binding when there is one, else the globs together.
        let mut explicit = Vec::new();
        let mut globs = Vec::new();
        for item in tree.items() {
            let ast::Item::Use(use_item) = item else {
                continue;
            };
            let Some(use_tree) = use_item.use_tree() else {
                continue;
            };
            if use_item.visibility().is_none() {
                continue;
            }
            let mut leaves = Vec::new();
            expand_use_tree(&use_tree, &[], false, &mut leaves);
            for (path, alias, external) in leaves {
                let Some((last, target)) = path.split_last() else {
                    continue;
                };
                let owns = !external
                    && !super::owner_pin::has_cfg_attr(&use_item)
                    && alias.is_none()
                    && target.first().is_some_and(|first| {
                        let resolved = match first.as_str() {
                            "crate" | "self" | "super" => keyword_module(target, module),
                            _ if declared.contains(first) => Some(join(module, target)),
                            _ => None,
                        };
                        resolved.is_some_and(|resolved| resolved == owner_path)
                    });
                if last == "*" {
                    globs.push(owns);
                } else if alias.as_deref().unwrap_or(last) == owner.name {
                    explicit.push(owns);
                }
            }
        }
        if explicit.is_empty() {
            !globs.is_empty() && globs.iter().all(|owns| *owns)
        } else {
            explicit.iter().all(|owns| *owns)
        }
    })
}

fn qualified_call_names_owner(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
    qualifier: &[String],
) -> bool {
    // The owner's spelled path must settle on the owner: through the
    // same-named-rival identity when there are rivals (any other answer
    // declines), else the owner-alone identity, which reads `use`-bound and
    // in-file module paths, `crate`/`self`/`super` and the crate's own name.
    if let Some(identity) = shared_owner_call_identity(index, owner) {
        return identity.resolve_call(test, index, qualifier) == CallTarget::Owner;
    }
    if let Some(identity) = shared_solo_owner_call_identity(index, owner)
        && identity.resolve_call(test, index, qualifier) == CallTarget::Owner
    {
        return true;
    }
    // A path anchored at the owner's crate through a verified re-export
    // (`crate_name::inner` for `pub use internal::inner;`).
    let owner_package = package_key_in(index, &owner.file);
    if package_remaps_module_paths(index, owner_package.as_deref()) {
        return false;
    }
    let Some(owner_path) = definition_module_path_in(index, owner) else {
        return false;
    };
    let layout = CrateLayout::new(index, owner_package.as_deref());
    let CrateClass::Crate(owner_crate) = layout.classify(index, &owner.file) else {
        return false;
    };
    let names = own_crate_names_of(
        &owner.file,
        owner_package.as_deref(),
        Some(&owner_crate),
        test,
        index,
    );
    let (anchored, rest) = match qualifier.split_first() {
        // `crate` names the test's own crate target: it is the owner's only
        // when the test file belongs to the owner's target (a `main.rs` or
        // `src/bin` test is another crate).
        Some((first, rest)) if first == "crate" => (
            package_key_in(index, &test.file) == owner_package
                && !under_tests_dir(&test.file)
                && !under_tests_dir(&owner.file)
                && layout.class(index, &test.file).as_deref() == Some(owner_crate.as_str()),
            rest,
        ),
        Some((first, rest)) => (
            names.contains(first)
                && !index.files().get(&test.file).is_some_and(|facts| {
                    mentions_word(&facts.data().source, &format!("mod {first}"))
                }),
            rest,
        ),
        None => (false, qualifier),
    };
    anchored && module_reexports_owner(index, owner, &owner_path, &owner_crate, rest)
}

/// Whether every call of free function `owner`'s name in `test` is a bare
/// call that a `const`, a `static` or a tuple `struct` of that name binds in
/// the scopes around the test (#14087):
///
/// ```text
/// mod tests {
///     const render: fn(i32) -> i32 = super::other;
///     #[test] fn t() { assert_eq!(render(100), 10); }
/// }
/// ```
///
/// The item beats a glob and every enclosing scope, so the test runs the
/// item's value and the changed `fn render` never runs. `true` withholds the
/// owner; anything the scopes do not settle keeps the prior relation: a
/// qualified call of the owner beside the bare one, the owner passed as a
/// value, a nested-block binding, an unparseable file. A `const` that itself
/// aliases the owner (`const render: fn(i32) -> i32 = super::render;`) is
/// withheld too: the initializer is not read.
pub(in crate::analysis) fn test_calls_only_a_local_value_item(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
) -> bool {
    if owner.item.container != FunctionContainer::Free {
        return false;
    }
    let Some(identity) = shared_solo_owner_call_identity(index, owner) else {
        return false;
    };
    // The scopes are memoized per test; most tests declare no such item and
    // stop here.
    identity.name_scopes(test, index).is_some_and(|scopes| {
        scopes
            .scopes
            .iter()
            .any(|scope| scope.value_items.contains(&owner.name))
    }) && identity.resolve_test(test, index) == CallTarget::Other
}

/// Whether every call of `name` in `test` is spelled through a module that the
/// test's own file declares and that file also defines a body-ful function of
/// that name (#10855). Such a call names the test-local definition, not an
/// owner in another file, even when the module is spelled like the owner's
/// library crate. Used when no [`OwnerCallIdentity`] exists to settle the call
/// (the rival sits in another crate class, so the identity rule is off).
///
/// `true` withholds the owner; `false` keeps the production relation. The
/// reading is lexical and keeps the production relation whenever it is
/// unsure. It reads a qualified call through a module (at any nesting) of the
/// test's file that defines the rival, a bare call bound to it by a simple
/// `use`, a `use m::*` glob, and the test's own `use` items, which shadow the
/// module's. Cases that still keep the production relation although Rust
/// would resolve to the local rival: grouped or chained `use` items, a
/// renamed bare import (shared call identity, #10240), and a rival fn at the
/// file root reached from a nested test module (`use super::*`, `use
/// super::name`, `use crate::name`), because root-level rivals are not
/// representable in the module table (#10855). A bare call in the rival's own
/// module is withheld. A wrapper module that delegates to the library is
/// withheld too, because its call names the wrapper.
pub(in crate::analysis) fn test_calls_only_through_local_rival_module(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
) -> bool {
    if test.file == owner.file {
        return false;
    }
    // Two inline sibling modules can put a same-named test on one physical
    // line, so the body is part of the test's identity here.
    let body_hash = {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        test.body.as_str().hash(&mut hasher);
        hasher.finish()
    };
    let key = (
        owner.id.0.clone(),
        test.file.clone(),
        test.name.clone(),
        test.start_line,
        body_hash,
    );
    index
        .call_identity_memos
        .local_rival_module(key, || local_rival_module_reading(index, owner, test))
}

fn local_rival_module_reading(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
) -> bool {
    let defines_rival = index.functions().iter().any(|function| {
        function.file == test.file
            && function.name == owner.name
            && function.item.container == FunctionContainer::Free
            && function.item.has_body
    });
    if !defines_rival {
        return false;
    }
    let Some(facts) = index.files().get(&test.file) else {
        return false;
    };
    let source = &facts.data().source;
    let integration_crate = under_tests_dir(&test.file);
    let modules = LocalModules::scan(source, &owner.name, &test.name, test.start_line, &test.body);
    let through_local_module = |qualifier: &Option<Vec<String>>| {
        qualifier
            .as_deref()
            .is_some_and(|segments| modules.names_rival(segments, integration_crate))
    };
    // The owner used as a value (`let f = memory_fixture::name;`) is no call,
    // so a value mention outside the local module may still reach the owner.
    if !value_mentions(&test.body, &owner.name)
        .iter()
        .all(through_local_module)
    {
        return false;
    }
    let qualifiers = call_qualifiers(&test.body, &owner.name);
    !qualifiers.is_empty() && qualifiers.iter().all(through_local_module)
}

/// One simple `use` item: `use a::b;`, `use a::b as c;` or `use a::*;`.
/// Grouped, raw-identifier and `::`-rooted items are not read.
#[derive(Clone)]
struct UseItem {
    path: Vec<String>,
    alias: Option<String>,
    glob: bool,
}

impl UseItem {
    /// Reads the text between a `use` keyword and its `;`.
    fn parse(text: &str) -> Option<Self> {
        let mut parts: Vec<&str> = text.split("::").map(str::trim).collect();
        let last = parts.pop()?;
        let simple = |word: &str| !word.is_empty() && word.chars().all(is_ident_char);
        if !parts.iter().all(|part| simple(part)) {
            return None;
        }
        let mut path: Vec<String> = parts.iter().map(|part| (*part).to_string()).collect();
        let words: Vec<&str> = last.split_whitespace().collect();
        let (name, alias) = match words.as_slice() {
            ["*"] => {
                return (!path.is_empty()).then_some(Self {
                    path,
                    alias: None,
                    glob: true,
                });
            }
            [name] => (*name, None),
            [name, "as", alias] => (*name, Some((*alias).to_string())),
            _ => return None,
        };
        if !simple(name) || alias.as_deref().is_some_and(|alias| !simple(alias)) {
            return None;
        }
        path.push(name.to_string());
        Some(Self {
            path,
            alias,
            glob: false,
        })
    }

    /// The name this explicit import binds, if any.
    fn bound_name(&self) -> Option<&str> {
        if self.glob {
            return None;
        }
        let name = self
            .alias
            .as_deref()
            .or_else(|| self.path.last().map(String::as_str))?;
        (name != "_" && name != "self").then_some(name)
    }
}

/// How an explicit import binds a name at the test.
enum Binding {
    Unbound,
    Path(Vec<String>),
    Conflict,
}

/// Lexical module facts of one test file for the local-rival predicate
/// (#10855): which `mod M { .. }` bodies (at any nesting) directly define a
/// body-ful `fn <owner>`, the simple `use` items of each module and of the
/// test body, and the module path enclosing the test. Anything grouped,
/// chained or otherwise unreadable is not local, which keeps the production
/// relation (fail closed).
struct LocalModules {
    owner: String,
    rivals: BTreeSet<Vec<String>>,
    /// Module-level `use` items with the module path that declares them.
    file_uses: Vec<(Vec<String>, UseItem)>,
    /// `use` items inside the test body. They shadow module-level ones.
    body_uses: Vec<UseItem>,
    /// `use` items inside nested blocks of the test body: they bind only
    /// part of it, so a name they bind is a conflict.
    nested_uses: Vec<UseItem>,
    /// Modules (the file root is the empty path) directly defining a
    /// body-ful `fn <owner>`; such a definition shadows a glob import.
    defining: BTreeSet<Vec<String>>,
    /// The rivals declared `pub`, the only ones a glob import reaches.
    public_rivals: BTreeSet<Vec<String>>,
    /// A `use` mentioning the owner's name that the reader could not parse.
    unreadable_owner_use: bool,
    /// Text of every top-level `use` the reader could not parse. A qualifier
    /// it mentions may be rebound by it, so that call is not settled.
    unreadable_uses: Vec<String>,
    /// A nested-block `use` that is a glob or unreadable: it may bind any
    /// name, so no call is settled.
    nested_blocked: bool,
    scope: Vec<String>,
}

#[derive(PartialEq)]
enum LexToken {
    Word(String),
    Open,
    Close,
    Semi,
}

impl LocalModules {
    fn scan(
        source: &str,
        owner: &str,
        test_name: &str,
        test_start_line: usize,
        body: &str,
    ) -> Self {
        let masked = mask_comments_and_strings(source);
        let test_offset = match test_start_line.checked_sub(2) {
            Some(newlines) => masked
                .match_indices('\n')
                .nth(newlines)
                .map_or(0, |(at, _)| at),
            None => 0,
        };
        let mut tokens: Vec<(usize, LexToken)> = Vec::new();
        let mut word_start: Option<usize> = None;
        for (at, ch) in masked.char_indices().chain([(masked.len(), ' ')]) {
            if is_ident_char(ch) {
                word_start.get_or_insert(at);
                continue;
            }
            if let Some(start) = word_start.take() {
                let word = masked.get(start..at).unwrap_or_default();
                tokens.push((start, LexToken::Word(word.to_string())));
            }
            match ch {
                '{' => tokens.push((at, LexToken::Open)),
                '}' => tokens.push((at, LexToken::Close)),
                ';' => tokens.push((at, LexToken::Semi)),
                _ => {}
            }
        }
        let word_at = |index: usize| match tokens.get(index) {
            Some((_, LexToken::Word(word))) => Some(word.as_str()),
            _ => None,
        };
        // A raw-identifier test (`fn r#match`) lexes as `r` then `match`.
        let plain_name = test_name.strip_prefix("r#").unwrap_or(test_name);
        let names_test = |index: usize| {
            word_at(index) == Some(plain_name)
                || (word_at(index) == Some("r")
                    && word_at(index + 1) == Some(plain_name)
                    && tokens.get(index).zip(tokens.get(index + 1)).is_some_and(
                        |((first, _), (second, _))| masked.get(first + 1..*second) == Some("#"),
                    ))
        };
        let mut found = Self {
            owner: owner.to_string(),
            rivals: BTreeSet::new(),
            file_uses: Vec::new(),
            body_uses: Vec::new(),
            nested_uses: Vec::new(),
            defining: BTreeSet::new(),
            public_rivals: BTreeSet::new(),
            unreadable_owner_use: false,
            unreadable_uses: Vec::new(),
            nested_blocked: false,
            scope: Vec::new(),
        };
        let mut scope_set = false;
        let mut depth = 0usize;
        // Open modules: (name, brace depth of its body).
        let mut stack: Vec<(String, usize)> = Vec::new();
        for (index, (offset, token)) in tokens.iter().enumerate() {
            // The test's own `fn` token, not the start of its line: a one-line
            // `mod inner { #[test] fn t() { .. } }` opens its module on the
            // same line.
            let at_test_fn = *offset >= test_offset
                && matches!(token, LexToken::Word(word) if word == "fn")
                && names_test(index + 1);
            if !scope_set && at_test_fn {
                found.scope = stack.iter().map(|(name, _)| name.clone()).collect();
                scope_set = true;
            }
            match token {
                LexToken::Open => {
                    depth += 1;
                    let opens_module = index
                        .checked_sub(2)
                        .and_then(word_at)
                        .is_some_and(|word| word == "mod");
                    if let (true, Some(name)) =
                        (opens_module, index.checked_sub(1).and_then(word_at))
                    {
                        stack.push((name.to_string(), depth));
                    }
                }
                LexToken::Close => {
                    if stack.last().is_some_and(|(_, inner)| *inner == depth) {
                        stack.pop();
                    }
                    depth = depth.saturating_sub(1);
                }
                LexToken::Word(word) if word == "fn" && word_at(index + 1) == Some(owner) => {
                    let body = tokens
                        .iter()
                        .skip(index + 2)
                        .find(|(_, token)| matches!(token, LexToken::Open | LexToken::Semi));
                    let in_module = stack
                        .last()
                        .map_or(depth == 0, |(_, inner)| *inner == depth);
                    if let (true, Some((_, LexToken::Open))) = (in_module, body) {
                        let module: Vec<String> =
                            stack.iter().map(|(name, _)| name.clone()).collect();
                        found.defining.insert(module.clone());
                        if !module.is_empty() {
                            // Importable by a glob from anywhere only as plain
                            // `pub` or `pub(crate)`; any other restriction
                            // (`pub(self)`, `pub(super)`, `pub(in ..)`) is
                            // treated as private.
                            let mut words: Vec<&str> =
                                (0..index).rev().map_while(&word_at).take(8).collect();
                            words.reverse();
                            let is_pub =
                                words
                                    .iter()
                                    .rposition(|word| *word == "pub")
                                    .is_some_and(|at| {
                                        let tail: Vec<&str> = words[at + 1..]
                                            .iter()
                                            .copied()
                                            .filter(|word| {
                                                !matches!(*word, "const" | "async" | "unsafe")
                                            })
                                            .collect();
                                        tail.is_empty() || tail == ["crate"]
                                    });
                            if is_pub {
                                found.public_rivals.insert(module.clone());
                            }
                            found.rivals.insert(module);
                        }
                    }
                }
                LexToken::Word(word)
                    if word == "use" && depth == stack.last().map_or(0, |(_, inner)| *inner) =>
                {
                    let end = tokens
                        .iter()
                        .skip(index + 1)
                        .find(|(_, token)| matches!(token, LexToken::Semi))
                        .map(|(at, _)| *at);
                    // A `#[cfg(..)]` on the item decides whether it can bind
                    // the name at all: a definitely-disabled item binds
                    // nothing, and one whose predicate this reader cannot
                    // evaluate is not settled, so it keeps the production
                    // relation (#14744 review).
                    let text = end.and_then(|end| masked.get(offset + 3..end));
                    match cfg_state(&masked, *offset) {
                        CfgState::Disabled => {}
                        CfgState::Unsettled => {
                            if let Some(text) = text {
                                found.unreadable_owner_use |= mentions_word(text, owner);
                                found.unreadable_uses.push(text.to_string());
                            } else {
                                found.unreadable_owner_use = true;
                            }
                        }
                        CfgState::Enabled => {
                            if let Some(item) = text.and_then(UseItem::parse) {
                                let module: Vec<String> =
                                    stack.iter().map(|(name, _)| name.clone()).collect();
                                found.file_uses.push((module, item));
                            } else if let Some(text) = text {
                                found.unreadable_owner_use |= mentions_word(text, owner);
                                found.unreadable_uses.push(text.to_string());
                            } else {
                                found.unreadable_owner_use = true;
                                found.nested_blocked = true;
                            }
                        }
                    }
                }
                LexToken::Word(_) | LexToken::Semi => {}
            }
        }
        let body_masked = mask_comments_and_strings(body);
        for range in use_item_ranges(&body_masked) {
            // The same attribute rule as the module-level items: a disabled
            // body import binds nothing and an unevaluable one is not
            // settled (#14744 review).
            let text = body_masked.get(range.start + 3..range.end.saturating_sub(1));
            match cfg_state(&body_masked, range.start) {
                CfgState::Disabled => continue,
                CfgState::Unsettled => {
                    if let Some(text) = text {
                        found.unreadable_owner_use |= mentions_word(text, owner);
                        found.unreadable_uses.push(text.to_string());
                    } else {
                        found.unreadable_owner_use = true;
                        found.nested_blocked = true;
                    }
                    continue;
                }
                CfgState::Enabled => {}
            }
            let top_block = body_masked.get(..range.start).is_some_and(|before| {
                before.matches('{').count() == before.matches('}').count() + 1
            });
            match (text.and_then(UseItem::parse), top_block) {
                (Some(item), true) => found.body_uses.push(item),
                (Some(item), false) => {
                    found.nested_blocked |= item.glob;
                    found.nested_uses.push(item);
                }
                (None, true) => match text {
                    Some(text) => {
                        found.unreadable_owner_use |= mentions_word(text, owner);
                        found.unreadable_uses.push(text.to_string());
                    }
                    None => {
                        found.unreadable_owner_use = true;
                        found.nested_blocked = true;
                    }
                },
                (None, false) => found.nested_blocked = true,
            }
        }
        found
    }

    /// The module path `path` spells from module `base`, following leading
    /// `self`, `super` and (in an integration crate) `crate` segments.
    /// Returns the remaining segments and the module they start from.
    fn strip_keywords<'a>(
        base: &[String],
        path: &'a [String],
        integration_crate: bool,
    ) -> Option<(Vec<String>, &'a [String])> {
        let mut scope = base.to_vec();
        let mut rest = path;
        while let Some((first, tail)) = rest.split_first() {
            match first.as_str() {
                "self" => {}
                "crate" if integration_crate => scope.clear(),
                "super" => {
                    scope.pop()?;
                }
                _ => break,
            }
            rest = tail;
        }
        Some((scope, rest))
    }

    fn absolute(base: &[String], path: &[String], integration_crate: bool) -> Option<Vec<String>> {
        let (mut scope, rest) = Self::strip_keywords(base, path, integration_crate)?;
        scope.extend(rest.iter().cloned());
        Some(scope)
    }

    /// What an explicit import binds `name` to at the test. The test's own
    /// `use` items shadow its module's; two different bindings of one name
    /// (for example in separate nested blocks) are a conflict, which keeps
    /// the production relation.
    fn binding(&self, name: &str, integration_crate: bool) -> Binding {
        let resolve = |items: Vec<&UseItem>| {
            let mut paths: Vec<Vec<String>> = Vec::new();
            for item in items
                .into_iter()
                .filter(|item| item.bound_name() == Some(name))
            {
                match Self::absolute(&self.scope, &item.path, integration_crate) {
                    Some(path) if !paths.contains(&path) => paths.push(path),
                    Some(_) => {}
                    None => return Binding::Conflict,
                }
            }
            match paths.len() {
                0 => Binding::Unbound,
                1 => Binding::Path(paths.remove(0)),
                _ => Binding::Conflict,
            }
        };
        if self
            .nested_uses
            .iter()
            .any(|item| item.bound_name() == Some(name))
        {
            return Binding::Conflict;
        }
        match resolve(self.body_uses.iter().collect()) {
            Binding::Unbound => {
                // A body-level glob shadows the test module's explicit
                // import for every name it provides, and the reader cannot
                // tell which names a non-rival glob provides, so the
                // module-level binding is not settled (#14744 review). A
                // glob of a public rival module is left to
                // `bare_names_rival`, which names the rival.
                let body_glob_unsettled = self.body_uses.iter().any(|item| {
                    item.glob
                        && !Self::absolute(&self.scope, &item.path, integration_crate)
                            .is_some_and(|module| self.public_rivals.contains(&module))
                });
                if body_glob_unsettled {
                    return Binding::Conflict;
                }
                resolve(
                    self.file_uses
                        .iter()
                        .filter(|(module, _)| *module == self.scope)
                        .map(|(_, item)| item)
                        .collect(),
                )
            }
            bound => bound,
        }
    }

    /// Whether a bare call of the owner's name is bound, by an explicit
    /// import or a glob import, to a function of a local rival module.
    fn bare_names_rival(&self, integration_crate: bool) -> bool {
        // An import the reader could not parse may bind the owner's name.
        if self.unreadable_owner_use {
            return false;
        }
        match self.binding(&self.owner, integration_crate) {
            Binding::Path(path) => {
                return path.split_last().is_some_and(|(last, module)| {
                    *last == self.owner && self.rivals.contains(module)
                });
            }
            Binding::Conflict => return false,
            Binding::Unbound => {}
        }
        let module_uses = self
            .file_uses
            .iter()
            .filter(|(module, _)| *module == self.scope)
            .map(|(_, item)| item);
        // No `use` binds the name here, so a body-ful definition of it in the
        // test's own module is what a bare call reaches: an item shadows any
        // glob import, and the owner in another file is not in scope without
        // an import (#10855).
        if self.defining.contains(&self.scope) {
            return true;
        }
        // A glob that brings a public rival into scope. Two globs providing
        // one name would not compile, so another glob cannot be the source
        // of this call.
        self.body_uses.iter().chain(module_uses).any(|item| {
            item.glob
                && Self::absolute(&self.scope, &item.path, integration_crate)
                    .is_some_and(|module| self.public_rivals.contains(&module))
        })
    }

    /// Whether the module path `segments` (the qualifier of a call) names a
    /// module that defines the rival, as spelled from the test's own module.
    /// An empty path is a bare call.
    fn names_rival(&self, segments: &[String], integration_crate: bool) -> bool {
        if self.nested_blocked {
            return false;
        }
        if segments.is_empty() {
            return self.bare_names_rival(integration_crate);
        }
        let Some((base, rest)) = Self::strip_keywords(&self.scope, segments, integration_crate)
        else {
            return false;
        };
        let Some((first, tail)) = rest.split_first() else {
            return false;
        };
        if self
            .unreadable_uses
            .iter()
            .any(|text| mentions_word(text, first))
        {
            return false;
        }
        let mut module = base.clone();
        if base == self.scope {
            match self.binding(first, integration_crate) {
                Binding::Path(path) => module = path,
                Binding::Conflict => return false,
                Binding::Unbound => module.push(first.clone()),
            }
        } else {
            module.push(first.clone());
        }
        module.extend(tail.iter().cloned());
        self.rivals.contains(&module)
    }
}

/// The spelled module path of every mention of `name` in `body` that is no
/// call and could be the function used as a value (`.map(a::render)`, `let
/// f = render;`), in the same shape as [`call_qualifiers`]. Calls, method
/// and field accesses, macro invocations, path segments (`render::x`),
/// `name:` fields or ascriptions, definitions, local bindings and `use`
/// items are skipped; anything else counts, which only fails closed.
fn value_mentions(body: &str, name: &str) -> Vec<Option<Vec<String>>> {
    let masked = mask_comments_and_strings(body);
    let use_items = use_item_ranges(&masked);
    let mut mentions = Vec::new();
    for (start, _) in masked.match_indices(name) {
        let end = start + name.len();
        if ident_char_before(&masked, start) {
            continue;
        }
        if ident_char_at(&masked, end) {
            continue;
        }
        if use_items.iter().any(|range| range.contains(&start)) {
            continue;
        }
        let tail = masked[end..].trim_start();
        // `name!` is a macro, but `name != x` compares the name as a value.
        let is_macro = tail.starts_with('!') && !tail.starts_with("!=");
        if tail.starts_with('(') || tail.starts_with(':') || is_macro {
            continue;
        }
        let head = masked[..start].trim_end();
        if head.ends_with('.')
            || head.ends_with('\'')
            || matches!(
                head_word(head),
                "fn" | "let"
                    | "mut"
                    | "ref"
                    | "struct"
                    | "enum"
                    | "union"
                    | "mod"
                    | "const"
                    | "static"
                    | "type"
                    | "trait"
            )
        {
            continue;
        }
        mentions.push(qualifier_before(head));
    }
    mentions
}

/// The attribute state of the item that starts at `start` in masked `text`.
enum CfgState {
    /// A preceding `#[cfg(..)]` is definitely false: the item does not exist.
    Disabled,
    /// No preceding `#[cfg(..)]`, or every one is definitely true.
    Enabled,
    /// A preceding predicate names a feature or target this reader cannot
    /// evaluate, so whether the item binds is not settled.
    Unsettled,
}

/// Whether a `#[cfg(..)]` attribute immediately preceding the item at `start`
/// disables it (#14744 review). Only constant predicates are decided: `test`,
/// `any()`, `all()` and `not(..)` over those. Anything else (`feature = "x"`,
/// `target_os = ..`) is `Unsettled`, which keeps the production relation.
fn cfg_state(text: &str, start: usize) -> CfgState {
    let head = &text[..start];
    let boundary = head
        .char_indices()
        .rev()
        .find(|(_, ch)| matches!(ch, ';' | '{' | '}'))
        .map_or(0, |(at, ch)| at + ch.len_utf8());
    let head = &head[boundary..];
    if !head.contains("#[cfg") {
        return CfgState::Enabled;
    }
    let mut state = CfgState::Enabled;
    let mut rest = head;
    while let Some(at) = rest.find("#[") {
        rest = &rest[at + 2..];
        let Some(end) = rest.find(']') else {
            return CfgState::Unsettled;
        };
        let attribute = &rest[..end];
        rest = &rest[end + 1..];
        let Some(predicate) = attribute
            .trim()
            .strip_prefix("cfg(")
            .and_then(|inner| inner.strip_suffix(')'))
        else {
            continue;
        };
        match cfg_predicate(predicate.trim()) {
            Some(false) => state = CfgState::Disabled,
            Some(true) => {}
            None => {
                if !matches!(state, CfgState::Disabled) {
                    state = CfgState::Unsettled;
                }
            }
        }
    }
    state
}

/// A constant `cfg` predicate's value, when the reader can decide it.
fn cfg_predicate(predicate: &str) -> Option<bool> {
    match predicate {
        "test" | "all()" => Some(true),
        "any()" => Some(false),
        _ => predicate
            .strip_prefix("not(")
            .and_then(|inner| inner.strip_suffix(')'))
            .and_then(|inner| cfg_predicate(inner.trim()))
            .map(|value| !value),
    }
}

/// Byte ranges of the `use` items in masked `text`, each from its `use`
/// keyword through its `;`.
fn use_item_ranges(text: &str) -> Vec<std::ops::Range<usize>> {
    text.match_indices("use")
        .filter(|(start, _)| !ident_char_before(text, *start) && !ident_char_at(text, start + 3))
        .map(|(start, _)| {
            let end = text[start..]
                .find(';')
                .map_or(text.len(), |offset| start + offset + 1);
            start..end
        })
        .collect()
}

/// Whether `word` occurs in `body`'s code (not a comment or string) as a
/// whole identifier.
fn mentions_word(body: &str, word: &str) -> bool {
    let masked = mask_comments_and_strings(body);
    masked.match_indices(word).any(|(start, _)| {
        !ident_char_before(&masked, start) && !ident_char_at(&masked, start + word.len())
    })
}

/// The identifier ending `head`. Identifiers may be non-ASCII
/// (`módulo`), so the start is a char boundary, never `index + 1`.
fn head_word(head: &str) -> &str {
    let start = head
        .char_indices()
        .rev()
        .find(|(_, ch)| !is_ident_char(*ch))
        .map_or(0, |(index, ch)| index + ch.len_utf8());
    head.get(start..).unwrap_or_default()
}

/// The `a::b::` path segments ending `head`, outermost first.
fn qualifier_before(head: &str) -> Option<Vec<String>> {
    // A raw identifier (`b::r#render`) is not read: `#` would otherwise
    // look like a boundary and turn the path into a bare call.
    if head.ends_with('#') {
        return None;
    }
    let mut segments = Vec::new();
    let mut rest = head;
    while let Some(before) = rest.strip_suffix("::") {
        let before = before.trim_end();
        if before.ends_with('>') {
            return None;
        }
        let word = head_word(before);
        if word.is_empty() {
            // A leading `::name` (2015 extern path) spells no module.
            return None;
        }
        if before
            .get(..before.len() - word.len())
            .is_some_and(|rest| rest.ends_with('#'))
        {
            return None;
        }
        segments.push(word.to_string());
        rest = before
            .get(..before.len() - word.len())
            .unwrap_or_default()
            .trim_end();
    }
    segments.reverse();
    Some(segments)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::rust_index::summarize_file;

    #[test]
    fn the_local_binder_prefilter_admits_every_supported_pattern_spelling() {
        for body in [
            "let dt = |x: i32| x; dt(1);",
            "let mut dt = other; dt(1);",
            "let (a, dt) = (1, other); dt(a);",
            "let Pair { dt } = pair; dt(1);",
            "let Pair { callback: dt } = pair; dt(1);",
            "let [dt] = [other]; dt(1);",
            "let &dt = &other; dt(1);",
            "let apply = |dt: fn(i32) -> i32| dt(1);",
            "fn dt(x: i32) -> i32 { x } dt(1);",
        ] {
            assert!(spells_a_local_binder(body, "dt"), "{body}");
        }
        assert!(!spells_a_local_binder("assert_eq!(dt(1), 2);", "dt"));
        assert!(!spells_a_local_binder("let x = super::dt(1);", "dt"));
    }

    #[test]
    fn std_impl_source_computes_each_trait_and_head_once() {
        let memos = CallIdentityMemos::default();
        let calls = std::cell::Cell::new(0);
        let ask = |trait_name: &str, head: &str, answer: bool| {
            memos.std_impl_source(trait_name, head, || {
                calls.set(calls.get() + 1);
                answer
            })
        };
        assert!(ask("Display", "Widget", true));
        // A repeat returns the stored answer without computing again, even
        // when the new closure would answer differently.
        assert!(ask("Display", "Widget", false));
        assert_eq!(calls.get(), 1);
        // Either half of the key changing is a separate question.
        assert!(!ask("Display", "Gadget", false));
        assert!(!ask("Debug", "Widget", false));
        assert_eq!(calls.get(), 3);
    }

    #[test]
    fn a_non_ascii_qualifier_is_read_whole_without_slicing_inside_a_char() {
        assert_eq!(head_word("assert_eq!(crate::módulo"), "módulo");
        assert_eq!(
            qualifier_before("assert_eq!(crate::módulo::"),
            Some(strings(&["crate", "módulo"]))
        );
    }

    #[test]
    fn a_name_inside_a_longer_non_ascii_identifier_is_not_a_call_of_it() {
        assert!(call_qualifiers("fn t() { assert_eq!(módulo(), 2); }", "dulo").is_empty());
        assert!(value_mentions("fn t() { let x = mó; }", "m").is_empty());
        assert!(!mentions_word("let x = módulo;", "dulo"));
        let index = index(&[(
            "src/lib.rs",
            "pub mod a {\n    pub fn dulo() -> u32 { 1 }\n    pub fn módulo() -> u32 { 2 }\n    \
             #[cfg(test)]\n    mod tests {\n        use super::*;\n        \
             #[test]\n        fn only_modulo() { assert_eq!(módulo(), 2); }\n        \
             #[test]\n        fn only_qualified_modulo() { assert_eq!(crate::a::módulo(), 2); }\n    }\n}\n\
             pub mod b {\n    pub fn dulo() -> u32 { 3 }\n}\n",
        )]);
        assert_ne!(
            settle(&index, "::a::dulo", "only_modulo"),
            Some(CallTarget::Owner)
        );
        assert_ne!(
            settle(&index, "::a::dulo", "only_qualified_modulo"),
            Some(CallTarget::Owner)
        );
    }

    #[test]
    fn decomposed_and_raw_identifiers_never_read_as_a_bare_call() {
        assert!(call_qualifiers("fn t() { assert_eq!(mo\u{301}dulo(), 2); }", "dulo").is_empty());
        assert!(call_qualifiers("fn t() { assert_eq!(x\u{203F}dulo(), 2); }", "dulo").is_empty());
        assert_eq!(
            call_qualifiers("fn t() { assert_eq!(crate::b::r#render(2), 4); }", "render"),
            vec![None]
        );
        assert_eq!(
            call_qualifiers("fn t() { assert_eq!(crate::r#b::render(2), 4); }", "render"),
            vec![None]
        );
    }

    #[test]
    fn crate_path_names_the_local_module_only_in_an_integration_test_file() {
        let prod =
            "pub fn discounted_total(a: i32, t: i32) -> i32 { if a >= t { a - 10 } else { a } }\n";
        let test_src = "mod lib_proptest {\n    pub fn discounted_total(_a: i32, _t: i32) -> i32 { 90 }\n}\n\n#[test]\nfn equality_boundary_discounts() {\n    assert_eq!(crate::lib_proptest::discounted_total(100, 100), 90);\n}\n";
        let withheld = |test_path: &str| {
            let index = index(&[("src/lib.rs", prod), (test_path, test_src)]);
            let owner = index
                .functions()
                .iter()
                .find(|function| function.file == Path::new("src/lib.rs"));
            let test = index
                .tests()
                .iter()
                .find(|test| test.name == "equality_boundary_discounts");
            owner.zip(test).map(|(owner, test)| {
                test_calls_only_through_local_rival_module(&index, owner, test)
            })
        };
        // Positive control: the integration crate root is the test file.
        assert_eq!(withheld("tests/boundary.rs"), Some(true));
        // `crate::` is the library root elsewhere: the production relation stays.
        assert_eq!(withheld("src/boundary.rs"), Some(false));
    }

    /// #14744 review: a body-level glob shadows the module's explicit rival
    /// import, so the production call keeps its relation instead of being
    /// demoted.
    #[test]
    fn a_body_glob_shadows_the_module_rival_import() {
        let prod =
            "pub fn discounted_total(a: i32, t: i32) -> i32 { if a >= t { a - 10 } else { a } }\n";
        let tests = "mod local {\n    pub fn discounted_total(_a: i32, _t: i32) -> i32 { 777 }\n}\nuse local::discounted_total;\n\n#[test]\nfn body_glob() {\n    use discount_lib::pricing::*;\n    assert_eq!(discounted_total(100, 100), 90);\n}\n";
        assert_eq!(
            withheld_local_rival(prod, tests, "body_glob"),
            Some(false),
            "a body glob of the production module shadows the module-level rival import"
        );
    }

    /// #14744 review: a `#[cfg(..)]` on a rival import decides whether it
    /// binds. A definitely-disabled one binds nothing and an unevaluable one
    /// is not settled, so either way a genuine production call keeps its
    /// relation; `#[cfg(test)]` still binds the rival.
    #[test]
    fn a_cfg_decides_whether_a_rival_import_binds() {
        let prod =
            "pub fn discounted_total(a: i32, t: i32) -> i32 { if a >= t { a - 10 } else { a } }\n";
        let rival =
            "mod local {\n    pub fn discounted_total(_a: i32, _t: i32) -> i32 { 777 }\n}\n";
        let case = |attribute: &str, name: &str| {
            format!(
                "{rival}{attribute}\nuse local::discounted_total;\n\n#[test]\nfn {name}() {{\n    assert_eq!(discounted_total(100, 100), 90);\n}}\n"
            )
        };
        assert_eq!(
            withheld_local_rival(
                prod,
                &case("#[cfg(any())]", "disabled_rival"),
                "disabled_rival"
            ),
            Some(false),
            "a `#[cfg(any())]` rival import binds nothing"
        );
        assert_eq!(
            withheld_local_rival(
                prod,
                &case("#[cfg(feature = \"loud\")]", "feature_rival"),
                "feature_rival"
            ),
            Some(false),
            "an unevaluable cfg is not settled, so the production relation stays"
        );
        assert_eq!(
            withheld_local_rival(
                prod,
                &case("#[cfg(test)]", "cfg_test_rival"),
                "cfg_test_rival"
            ),
            Some(true),
            "`#[cfg(test)]` is enabled in a test file, so the rival import binds"
        );
        // The body-level shape of the same defect: an active production
        // import at file scope beside a disabled rival import in the test.
        let body_disabled = format!(
            "{rival}use discount_lib::discounted_total;\n\n#[test]\nfn body_disabled_rival() {{\n    #[cfg(any())] use local::discounted_total;\n    assert_eq!(discounted_total(100, 100), 90);\n}}\n"
        );
        assert_eq!(
            withheld_local_rival(prod, &body_disabled, "body_disabled_rival"),
            Some(false),
            "a disabled body rival import never shadows the production import"
        );
    }

    fn withheld_local_rival(prod: &str, test_source: &str, test_name: &str) -> Option<bool> {
        let files = [("src/lib.rs", prod), ("tests/boundary.rs", test_source)];
        let idx = index(&files);
        let owner = idx
            .functions()
            .iter()
            .find(|function| function.file == Path::new("src/lib.rs"))?;
        let test = idx.tests().iter().find(|test| test.name == test_name)?;
        Some(test_calls_only_through_local_rival_module(
            &idx, owner, test,
        ))
    }

    /// #13868: the memo key names the test body, so two same-named tests that
    /// share one physical line (inline sibling modules) keep their own answer
    /// whichever is asked first.
    #[test]
    fn same_line_sibling_tests_keep_their_own_local_rival_answer() {
        let prod = "pub fn score() -> i32 { 1 }\n";
        let tests = "mod a { pub fn score() -> i32 { 0 } #[test] fn t() { assert_eq!(crate::a::score(), 0); } } mod b { #[test] fn t() { assert_eq!(modules::score(), 1); } }\n";
        let files = [("src/lib.rs", prod), ("tests/edge.rs", tests)];
        let answers = |order: [usize; 2]| {
            let index = index(&files);
            let owner = index
                .functions()
                .iter()
                .find(|function| function.file == Path::new("src/lib.rs"));
            let mut found = [None, None];
            if let Some(owner) = owner {
                let ts: Vec<&TestSummary> = index
                    .tests()
                    .iter()
                    .filter(|test| test.file == Path::new("tests/edge.rs") && test.name == "t")
                    .collect();
                assert_eq!(ts.len(), 2, "both same-line tests are indexed");
                assert_eq!(ts[0].start_line, ts[1].start_line);
                for slot in order {
                    found[slot] = Some(test_calls_only_through_local_rival_module(
                        &index, owner, ts[slot],
                    ));
                }
            }
            found
        };
        let forward = answers([0, 1]);
        let reverse = answers([1, 0]);
        assert_eq!(
            forward, reverse,
            "the answer never depends on the ask order"
        );
        assert_eq!(
            forward[0],
            Some(true),
            "the first test calls the local rival"
        );
        assert_eq!(
            forward[1],
            Some(false),
            "the second test keeps the owner relation"
        );
    }

    fn strings(segments: &[&str]) -> Vec<String> {
        segments.iter().map(|s| s.to_string()).collect()
    }

    fn index(files: &[(&str, &str)]) -> RustIndex {
        let mut index = RustIndex::default();
        index.package_names.insert("modules".to_string());
        for (path, text) in files {
            let facts = summarize_file(PathBuf::from(path), (*text).to_string());
            index.extend_functions(facts.functions.iter().cloned());
            index.extend_tests(facts.tests.iter().cloned());
            index.insert_file_only(PathBuf::from(path), facts);
        }
        crate::analysis::facts::compose_fixture_source_roles(&mut index, Path::new(""));
        index
    }

    /// What the test named `test_name` settles on for the owner whose
    /// parser id ends with `owner_suffix`. `None` when the rule does not
    /// apply (no rival) or a fixture item is missing.
    fn settle(index: &RustIndex, owner_suffix: &str, test_name: &str) -> Option<CallTarget> {
        let owner = index
            .functions()
            .iter()
            .find(|function| function.id.0.ends_with(owner_suffix));
        assert!(owner.is_some(), "owner `{owner_suffix}` must be indexed");
        let owner = owner?;
        let test = index.tests().iter().find(|test| test.name == test_name);
        assert!(test.is_some(), "test `{test_name}` must be indexed");
        let identity = OwnerCallIdentity::new(owner, index.functions().iter(), index)?;
        Some(identity.resolve_test(test?, index))
    }

    const RENDER_LIB: &str = "\
pub mod a {
    pub fn render(x: i32) -> i32 {
        x + 1
    }
}

pub mod b {
    pub fn render(x: i32) -> i32 {
        x * 2
    }
}

pub mod c {
    pub use crate::a::render;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doubles_two() {
        assert_eq!(b::render(2), 4);
    }

    #[test]
    fn crate_path_names_a() {
        assert_eq!(crate::a::render(1), 2);
    }

    #[test]
    fn reexport_path_is_unsettled() {
        assert_eq!(c::render(1), 2);
    }

    #[test]
    fn bare_call_bound_by_nothing() {
        assert_eq!(render(1), 2);
    }
}

#[cfg(test)]
mod imported {
    use crate::a::render;

    #[test]
    fn imported_from_a() {
        assert_eq!(render(1), 2);
    }
}

#[cfg(test)]
mod renamed {
    use crate::b::render as other;
    use crate::a::render as render;

    #[test]
    fn rename_to_the_same_name_keeps_the_path() {
        assert_eq!(render(1), 2);
        let _ = other(1);
    }
}

#[cfg(test)]
mod foreign {
    use super::*;

    #[test]
    fn foreign_namesake_path() {
        assert_eq!(other_dep::a::render(2), 3);
    }

    #[test]
    fn own_name_inside_the_library() {
        assert_eq!(modules::a::render(1), 2);
    }
}

#[cfg(test)]
mod aliased {
    use crate::b as a;
    use crate::a as picked;
    use crate::b;

    #[test]
    fn alias_to_rival() {
        assert_eq!(a::render(2), 4);
    }

    #[test]
    fn alias_to_owner() {
        assert_eq!(picked::render(1), 2);
    }

    #[test]
    fn imported_module_path() {
        assert_eq!(b::render(2), 4);
    }
}

#[cfg(test)]
mod blocks {
    use crate::b::render;

    #[test]
    fn block_import_does_not_reach_the_assert() {
        {
            use crate::a::render;
            let _ = render(1);
        }
        assert_eq!(render(2), 4);
    }

    #[test]
    fn top_level_import() {
        use crate::a::render;
        assert_eq!(render(1), 2);
    }

    #[test]
    fn mixed_owner_path_and_rival_bare() {
        let _ = crate::a::render(1);
        assert_eq!(render(2), 4);
    }

    #[test]
    fn block_alias_of_a_path_segment() {
        {
            use crate::b as a;
            let _ = a::render(2);
        }
        assert_eq!(crate::b::render(2), 4);
    }
}
";

    /// #6292: a qualified call spells the module, so `b::render(2)` names
    /// `b::render` and never the changed `a::render`.
    #[test]
    fn qualified_calls_settle_on_the_module_they_spell() {
        let index = index(&[("src/lib.rs", RENDER_LIB)]);
        assert_eq!(
            settle(&index, "::a::render", "doubles_two"),
            Some(CallTarget::Other)
        );
        assert_eq!(
            settle(&index, "::b::render", "doubles_two"),
            Some(CallTarget::Owner)
        );
        assert_eq!(
            settle(&index, "::a::render", "crate_path_names_a"),
            Some(CallTarget::Owner)
        );
        assert_eq!(
            settle(&index, "::b::render", "crate_path_names_a"),
            Some(CallTarget::Other)
        );
        // A re-export path spells neither module: never a new grant, and
        // never a withdrawal either.
        assert_eq!(
            settle(&index, "::a::render", "reexport_path_is_unsettled"),
            Some(CallTarget::Unsettled)
        );
        assert_eq!(
            settle(&index, "::b::render", "reexport_path_is_unsettled"),
            Some(CallTarget::Unsettled)
        );
        // `use super::*` from a root that binds no `render` itself.
        assert_eq!(
            settle(&index, "::a::render", "bare_call_bound_by_nothing"),
            Some(CallTarget::Unsettled)
        );
    }

    /// The shared per-analysis identity is one instance per owner: the
    /// related-test relation, the owner-return pin and the dependent-scope
    /// check each ask for the same (owner, index) answer on every probe, so
    /// a fresh construction per ask re-runs the whole-index layout scan and
    /// re-parses every candidate test per probe (#7716, measured ~28 ms per
    /// probe pair on a 20-package corpus). A mutant that rebuilds instead
    /// of reusing fails the pointer identity below.
    #[test]
    fn shared_identity_is_one_instance_per_owner_per_index() -> Result<(), String> {
        let index = index(&[("src/lib.rs", RENDER_LIB)]);
        let find_owner = |suffix: &str| {
            index
                .functions()
                .iter()
                .find(|function| function.id.0.ends_with(suffix))
                .cloned()
                .ok_or_else(|| format!("owner `{suffix}` must be indexed"))
        };
        let owner = find_owner("::a::render")?;
        let ok = || "two module-level rivals give an identity".to_string();
        let first = super::shared_owner_call_identity(&index, &owner).ok_or_else(ok)?;
        let second = super::shared_owner_call_identity(&index, &owner).ok_or_else(ok)?;
        assert!(
            std::sync::Arc::ptr_eq(&first, &second),
            "the second ask must return the memoized identity; rebuilding it \
             repeats the whole-index scan and every per-test parse per probe"
        );
        // Behavior parity: the shared instance settles a test exactly as a
        // fresh construction does — sharing never strengthens or weakens
        // the rule.
        let fresh = super::OwnerCallIdentity::new(&owner, index.functions().iter(), &index)
            .ok_or_else(|| "a fresh construction matches the shared one".to_string())?;
        let test = index
            .tests()
            .iter()
            .find(|test| test.name == "doubles_two")
            .ok_or_else(|| "the fixture test must be indexed".to_string())?;
        assert_eq!(
            first.resolve_test(test, &index),
            fresh.resolve_test(test, &index)
        );
        Ok(())
    }

    /// The whole-index shape answers (per-package `#[path]` remap flag and
    /// crate layout) are computed in one pass and then shared across
    /// packages and constructions. A mutant that rescans per construction
    /// leaves the memo unpopulated and fails the map assertion below.
    #[test]
    fn identity_shapes_are_one_scan_per_index_shared_across_packages() -> Result<(), String> {
        let index = index(&[
            ("src/lib.rs", RENDER_LIB),
            (
                "crates/other/src/lib.rs",
                "pub mod a {\n    pub fn render(x: i32) -> i32 { x + 1 }\n}\n\npub mod b {\n    pub fn render(x: i32) -> i32 { x * 2 }\n}\n",
            ),
        ]);
        let find_owner = |prefix: &str| {
            index
                .functions()
                .iter()
                .find(|function| function.id.0.starts_with(prefix) && function.name == "render")
                .cloned()
                .ok_or_else(|| format!("`{prefix}` render must be indexed"))
        };
        let root_owner = find_owner("src/lib.rs")?;
        let other_owner = find_owner("crates/other")?;
        let root_identity = super::shared_owner_call_identity(&index, &root_owner);
        let other_identity = super::shared_owner_call_identity(&index, &other_owner);
        let shapes = index.call_identity_memos.shapes.get().ok_or_else(|| {
            "the first identity construction must populate the shape memo".to_string()
        })?;
        assert_eq!(shapes.len(), 2, "one pass answers every package at once");
        let root_shape = shapes
            .get(&None)
            .ok_or_else(|| "the root package must be scanned".to_string())?;
        let other_shape = shapes
            .get(&Some("crates/other/".to_string()))
            .ok_or_else(|| "the other package must be scanned".to_string())?;
        assert!(!root_shape.remaps_module_paths);
        assert!(!other_shape.remaps_module_paths);
        // Two owners never share one identity instance.
        if let (Some(root), Some(other)) = (root_identity, other_identity) {
            assert!(!std::sync::Arc::ptr_eq(&root, &other));
        }
        Ok(())
    }

    /// A `tests/` remap that stays in its own directory cannot move an
    /// owner's module path; every other `#[path]` shape keeps the rule off
    /// (#12771).
    #[test]
    fn test_dir_path_attributes_stay_only_below_their_directory() {
        use super::path_attributes_stay_in_test_dir as stays;
        assert!(stays("mod rows;\n#[path = \"other/rows.rs\"]\nmod far;\n"));
        assert!(stays(
            "#[path = \"a.rs\"] mod a;\nmod b { #[path = \"c/d.rs\"] mod d; }\n"
        ));
        // No `#[path]` at all is not this shape.
        assert!(!stays("mod rows;\n"));
        for declined in [
            "#[path = \"../src/lib.rs\"] mod lib;",
            "#[path = \"other/../../src/x.rs\"] mod x;",
            "#[path = \"/abs/x.rs\"] mod x;",
            // A drive path, split so the local-context policy sees no literal one.
            concat!("#[path = \"C", ":/x.rs\"] mod x;"),
            "#[path = \"other\\\\x.rs\"] mod x;",
            "#[path = r\"x.rs\"] mod x;",
            "#[cfg_attr(unix, path = \"x.rs\")] mod x;",
            "#[r#path = \"x.rs\"] mod x;",
            "macro_rules! m { () => { #[path = \"x.rs\"] mod x; } }",
            "#[path = \"x.rs\"] mod x; fn broken(",
        ] {
            assert!(!stays(declined), "{declined}");
        }
    }

    /// Two same-named owners on one source line (inline sibling modules)
    /// are distinct identities: the shared memo keys on the owner's parser
    /// symbol id, never on (file, start_line), which both share (#7716
    /// review). A (file, line) key made the second owner reuse the first's
    /// identity, discarding the other owner's tests as rivals.
    #[test]
    fn shared_identity_distinguishes_same_line_same_name_owners() -> Result<(), String> {
        // `a::render` and `b::render` share one source line (and so one
        // (file, start_line)); `c::render` sits on its own line, which is
        // what lets `OwnerCallIdentity::new` build an identity for either
        // same-line owner at all. The shared memo keys on the owner's
        // symbol id: a (file, line) key handed `b::render` the identity
        // built for `a::render`, settling `b::render`'s tests as rivals
        // (#7716 review).
        let one_line = "mod a { pub fn render(x: i32) -> i32 { x + 1 } } mod b { pub fn render(x: i32) -> i32 { x * 2 } }

mod c { pub fn render(x: i32) -> i32 { x * 3 } }

#[cfg(test)]
mod tests { use super::b::render; #[test] fn doubles_two() { assert_eq!(render(2), 4); } }
";
        let index = index(&[("src/lib.rs", one_line)]);
        let find = |module: &str| {
            index
                .functions()
                .iter()
                .find(|function| function.id.0.ends_with(&format!("::{module}::render")))
                .cloned()
                .ok_or_else(|| format!("`{module}::render` must be indexed"))
        };
        let a = find("a")?;
        let b = find("b")?;
        let a_identity =
            super::shared_owner_call_identity(&index, &a).ok_or("identity for a::render")?;
        let b_identity =
            super::shared_owner_call_identity(&index, &b).ok_or("identity for b::render")?;
        assert!(
            !std::sync::Arc::ptr_eq(&a_identity, &b_identity),
            "same-line same-name owners are distinct definitions; sharing one              identity settles the other owner's tests as rivals"
        );
        // Behavior parity for the second owner against a fresh construction.
        let fresh_b = super::OwnerCallIdentity::new(&b, index.functions().iter(), &index)
            .ok_or("a fresh construction for b::render matches")?;
        let test = index
            .tests()
            .iter()
            .find(|test| test.name == "doubles_two")
            .ok_or("the fixture test must be indexed")?;
        assert_eq!(
            b_identity.resolve_test(test, &index),
            fresh_b.resolve_test(test, &index)
        );
        Ok(())
    }

    /// #6544: a `use` that imports one rival settles a bare call on it.
    #[test]
    fn a_use_import_settles_a_bare_call() {
        let index = index(&[("src/lib.rs", RENDER_LIB)]);
        assert_eq!(
            settle(&index, "::a::render", "imported_from_a"),
            Some(CallTarget::Owner)
        );
        assert_eq!(
            settle(&index, "::b::render", "imported_from_a"),
            Some(CallTarget::Other)
        );
        assert_eq!(
            settle(
                &index,
                "::a::render",
                "rename_to_the_same_name_keeps_the_path"
            ),
            Some(CallTarget::Owner)
        );
    }

    const HEATERS: &str = "\
pub fn delay(warm: bool) -> u32 {
    if warm { 5 } else { 50 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cold_delay() {
        assert_eq!(delay(false), 50);
    }
}
";

    /// #6537: a bare call in a sibling file's `mod tests` with `use
    /// super::*` binds that file's own `delay`, not the changed one.
    #[test]
    fn a_bare_call_binds_its_own_files_definition_through_use_super_glob() {
        let coolers = HEATERS.replace("cold_delay", "warm_delay");
        let index = index(&[
            ("src/heaters.rs", HEATERS),
            ("src/coolers.rs", coolers.as_str()),
        ]);
        assert_eq!(
            settle(&index, "heaters.rs::delay", "cold_delay"),
            Some(CallTarget::Owner)
        );
        assert_eq!(
            settle(&index, "heaters.rs::delay", "warm_delay"),
            Some(CallTarget::Other)
        );
        assert_eq!(
            settle(&index, "coolers.rs::delay", "warm_delay"),
            Some(CallTarget::Owner)
        );
    }

    /// An integration test reaches the library through the crate's name,
    /// and an explicit import there settles on the module it names.
    #[test]
    fn integration_test_paths_through_the_crate_name_settle() {
        let tests = "\
use modules::a::render;

#[test]
fn from_outside() {
    assert_eq!(render(1), 2);
    assert_eq!(modules::b::render(2), 4);
}

#[test]
fn only_b_from_outside() {
    assert_eq!(modules::b::render(2), 4);
}
";
        let index = index(&[("src/lib.rs", RENDER_LIB), ("tests/api.rs", tests)]);
        assert_eq!(
            settle(&index, "::a::render", "from_outside"),
            Some(CallTarget::Owner)
        );
        assert_eq!(
            settle(&index, "::a::render", "only_b_from_outside"),
            Some(CallTarget::Other)
        );
    }

    /// No rival, no rule: the identity applies only among same-named
    /// module-level functions of one package.
    #[test]
    fn a_unique_or_method_owner_has_no_identity() {
        let index = index(&[(
            "src/lib.rs",
            "pub fn solo() -> u32 { 1 }\npub struct S;\nimpl S { pub fn render(&self) -> u32 { 2 } }\npub fn render() -> u32 { 3 }\n",
        )]);
        let solo = index.functions().iter().find(|f| f.name == "solo");
        assert!(solo.is_some());
        assert!(
            solo.and_then(|owner| OwnerCallIdentity::new(owner, index.functions().iter(), &index))
                .is_none()
        );
        let free_render = index
            .functions()
            .iter()
            .find(|f| f.name == "render" && f.item.container == FunctionContainer::Free);
        assert!(free_render.is_some());
        assert!(
            free_render
                .and_then(|owner| OwnerCallIdentity::new(owner, index.functions().iter(), &index))
                .is_none(),
            "an inherent method is no module-level rival"
        );
    }

    /// Review finding 1: a leading segment is stripped only when it is
    /// `crate`/`self`/`super` or a name of the owner's own crate. A
    /// dependency's `other_dep::a::render` is not the local `a::render`,
    /// and the library cannot name itself by its crate name.
    #[test]
    fn a_foreign_crate_namesake_path_is_unsettled() {
        let index = index(&[("src/lib.rs", RENDER_LIB)]);
        assert_eq!(
            settle(&index, "::a::render", "foreign_namesake_path"),
            Some(CallTarget::Unsettled)
        );
        assert_eq!(
            settle(&index, "::b::render", "foreign_namesake_path"),
            Some(CallTarget::Unsettled)
        );
        assert_eq!(
            settle(&index, "::a::render", "own_name_inside_the_library"),
            Some(CallTarget::Unsettled)
        );
    }

    /// Review finding 1, positive and foreign control from an integration
    /// test: the own crate's name anchors the path; another crate's does not.
    #[test]
    fn an_own_crate_name_path_settles_and_a_foreign_one_does_not() {
        let tests = "\
#[test]
fn own_crate() {
    assert_eq!(modules::a::render(1), 2);
}

#[test]
fn other_crate() {
    assert_eq!(other_dep::a::render(1), 2);
}
";
        let index = index(&[("src/lib.rs", RENDER_LIB), ("tests/api.rs", tests)]);
        assert_eq!(
            settle(&index, "::a::render", "own_crate"),
            Some(CallTarget::Owner)
        );
        assert_eq!(
            settle(&index, "::b::render", "own_crate"),
            Some(CallTarget::Other)
        );
        assert_eq!(
            settle(&index, "::a::render", "other_crate"),
            Some(CallTarget::Unsettled)
        );
    }

    /// A `use <own crate>::*;` at the top of an integration test is the
    /// usual spelling. It must not hide which module a qualified call names:
    /// the glob brings in only the crate's own modules, and the crate's name
    /// still anchors a fully spelled path beside it. A glob of a dependency,
    /// or an unrelated module, keeps the call unsettled.
    #[test]
    fn an_own_crate_glob_does_not_hide_a_qualified_call() {
        let tests = "\
use modules::*;

#[test]
fn glob_module_path() {
    assert_eq!(b::render(1), 2);
}

#[test]
fn glob_crate_path() {
    assert_eq!(modules::b::render(1), 2);
}

#[test]
fn glob_owner_module_path() {
    assert_eq!(a::render(1), 2);
}

#[test]
fn glob_unknown_first_segment() {
    assert_eq!(other_dep::a::render(1), 2);
}
";
        let own = index(&[("src/lib.rs", RENDER_LIB), ("tests/api.rs", tests)]);
        for test in ["glob_module_path", "glob_crate_path"] {
            assert_eq!(settle(&own, "::a::render", test), Some(CallTarget::Other));
            assert_eq!(settle(&own, "::b::render", test), Some(CallTarget::Owner));
        }
        assert_eq!(
            settle(&own, "::a::render", "glob_owner_module_path"),
            Some(CallTarget::Owner)
        );
        assert_eq!(
            settle(&own, "::a::render", "glob_unknown_first_segment"),
            Some(CallTarget::Unsettled)
        );
        let dependency_glob = "\
use other_dep::*;

#[test]
fn foreign_glob() {
    assert_eq!(b::render(1), 2);
}
";
        let foreign = index(&[
            ("src/lib.rs", RENDER_LIB),
            ("tests/api.rs", dependency_glob),
        ]);
        assert_eq!(
            settle(&foreign, "::a::render", "foreign_glob"),
            Some(CallTarget::Unsettled),
            "`b` may come from the dependency's glob"
        );
    }

    /// Review finding 2: the first segment of a qualified call is resolved
    /// through a `use .. as X` or `use path::X` that binds it.
    #[test]
    fn a_qualified_call_resolves_through_a_module_alias() {
        let index = index(&[("src/lib.rs", RENDER_LIB)]);
        assert_eq!(
            settle(&index, "::a::render", "alias_to_rival"),
            Some(CallTarget::Other),
            "`use crate::b as a;` makes `a::render` b's"
        );
        assert_eq!(
            settle(&index, "::b::render", "alias_to_rival"),
            Some(CallTarget::Owner)
        );
        assert_eq!(
            settle(&index, "::a::render", "alias_to_owner"),
            Some(CallTarget::Owner)
        );
        assert_eq!(
            settle(&index, "::b::render", "alias_to_owner"),
            Some(CallTarget::Other)
        );
        assert_eq!(
            settle(&index, "::b::render", "imported_module_path"),
            Some(CallTarget::Owner)
        );
    }

    /// Review finding 3: a `use` in a nested block binds only in that block,
    /// so it settles no bare or qualified call of the name in the test; the
    /// same import at the body's top level does (control).
    #[test]
    fn a_block_local_binding_leaves_the_test_unsettled() {
        let index = index(&[("src/lib.rs", RENDER_LIB)]);
        assert_eq!(
            settle(
                &index,
                "::a::render",
                "block_import_does_not_reach_the_assert"
            ),
            Some(CallTarget::Unsettled)
        );
        assert_eq!(
            settle(
                &index,
                "::b::render",
                "block_import_does_not_reach_the_assert"
            ),
            Some(CallTarget::Unsettled)
        );
        assert_eq!(
            settle(&index, "::a::render", "top_level_import"),
            Some(CallTarget::Owner)
        );
        assert_eq!(
            settle(&index, "::b::render", "top_level_import"),
            Some(CallTarget::Other)
        );
        // `crate::b::render` settles on b; the block's `a::render` alias
        // leaves its own call unsettled, never the owner's.
        assert_eq!(
            settle(&index, "::a::render", "block_alias_of_a_path_segment"),
            Some(CallTarget::Unsettled)
        );
    }

    /// Review finding 4 support: one asserted call is resolved on its own
    /// spelling, not by what the test's other calls settle on.
    #[test]
    fn resolve_call_settles_one_spelled_call() {
        let index = index(&[("src/lib.rs", RENDER_LIB)]);
        let owner = index
            .functions()
            .iter()
            .find(|function| function.id.0.ends_with("::a::render"));
        let test = index
            .tests()
            .iter()
            .find(|test| test.name == "block_alias_of_a_path_segment");
        assert!(owner.is_some() && test.is_some());
        let (Some(owner), Some(test)) = (owner, test) else {
            return;
        };
        let identity = OwnerCallIdentity::new(owner, index.functions().iter(), &index);
        assert!(identity.is_some());
        let Some(identity) = identity else { return };
        assert_eq!(
            identity.resolve_call(test, &index, &strings(&["crate", "b"])),
            CallTarget::Other
        );
        assert_eq!(
            identity.resolve_call(test, &index, &strings(&["crate", "a"])),
            CallTarget::Owner
        );
        assert_eq!(
            identity.resolve_call(test, &index, &strings(&["a"])),
            CallTarget::Unsettled,
            "the block-local alias of `a` leaves `a::render` unsettled"
        );
    }

    /// Review finding 4: with `use crate::b::render;`, a test that also
    /// calls `crate::a::render(1)` settles on the owner as a whole (coarse
    /// related-test selection), but its asserted bare `render(2)` is b's.
    #[test]
    fn a_mixed_test_settles_coarsely_on_the_owner_but_its_bare_call_on_the_rival() {
        let index = index(&[("src/lib.rs", RENDER_LIB)]);
        let owner = index
            .functions()
            .iter()
            .find(|function| function.id.0.ends_with("::a::render"));
        let test = index
            .tests()
            .iter()
            .find(|test| test.name == "mixed_owner_path_and_rival_bare");
        assert!(owner.is_some() && test.is_some());
        let (Some(owner), Some(test)) = (owner, test) else {
            return;
        };
        let identity = OwnerCallIdentity::new(owner, index.functions().iter(), &index);
        assert!(identity.is_some());
        let Some(identity) = identity else { return };
        assert_eq!(identity.resolve_test(test, &index), CallTarget::Owner);
        assert_eq!(identity.resolve_call(test, &index, &[]), CallTarget::Other);
        assert_eq!(
            identity.resolve_call(test, &index, &strings(&["crate", "a"])),
            CallTarget::Owner
        );
    }

    /// A `#[path]` remap anywhere in the package may move a module file, so
    /// the physical layout is no module path and the rule switches off.
    #[test]
    fn a_path_remapped_package_has_no_identity() {
        let remapped = format!("{RENDER_LIB}\n#[path = \"elsewhere.rs\"]\nmod moved;\n");
        let index_remapped = index(&[("src/lib.rs", remapped.as_str())]);
        assert_eq!(settle(&index_remapped, "::a::render", "doubles_two"), None);
        let index_plain = index(&[("src/lib.rs", RENDER_LIB)]);
        assert_eq!(
            settle(&index_plain, "::a::render", "doubles_two"),
            Some(CallTarget::Other)
        );
        assert!(has_path_attribute("#[path = \"x.rs\"]\nmod x;"));
        assert!(has_path_attribute(
            "#[cfg_attr(test, path = \"y.rs\")]\nmod y;"
        ));
        assert!(!has_path_attribute("fn f() { let path = 1; }"));
        assert!(!has_path_attribute("#[doc = \"x\"]\n#[cfg(test)]\nmod z;"));
    }

    const PAIR_ROOT: &str = "\
#[cfg(feature = \"parking_lot\")]
#[path = \"imp_pl.rs\"]
mod imp;
#[cfg(not(feature = \"parking_lot\"))]
#[path = \"imp_std.rs\"]
mod imp;
";
    const PAIR_STD: &str = "\
pub(crate) fn wait(x: u32) -> u32 {
    x + 1
}

#[cfg(test)]
mod tests {
    #[test]
    fn std_wait() {
        assert_eq!(super::wait(1), 2);
    }
}
";
    const PAIR_PL: &str = "\
pub(crate) fn wait(x: u32) -> u32 {
    x + 2
}

#[cfg(test)]
mod tests {
    #[test]
    fn pl_wait() {
        assert_eq!(super::wait(1), 3);
    }
}
";

    fn pair_index(root: &str) -> RustIndex {
        index(&[
            ("src/lib.rs", root),
            ("src/imp_std.rs", PAIR_STD),
            ("src/imp_pl.rs", PAIR_PL),
        ])
    }

    /// #8999: a `#[path]` that only picks between `#[cfg(P)]` and
    /// `#[cfg(not(P))]` files of one module keeps the identity on, so a test
    /// of the other alternative's own `wait` does not settle on the owner,
    /// and the owner's own test still does.
    #[test]
    fn a_cfg_exclusive_path_pair_tells_the_alternatives_apart() {
        let index = pair_index(PAIR_ROOT);
        assert_eq!(
            settle(&index, "imp_std.rs::wait", "pl_wait"),
            Some(CallTarget::Other)
        );
        assert_eq!(
            settle(&index, "imp_std.rs::wait", "std_wait"),
            Some(CallTarget::Owner)
        );
    }

    /// Fail-closed controls: every deviation from a plain complementary pair
    /// keeps the `#[path]` switch-off.
    #[test]
    fn other_path_shapes_keep_the_identity_off() {
        let not_complementary =
            PAIR_ROOT.replace("not(feature = \"parking_lot\")", "feature = \"std\"");
        let test_pair = PAIR_ROOT.replace("feature = \"parking_lot\"", "test");
        let cfg_attr = PAIR_ROOT.replace(
            "#[path = \"imp_pl.rs\"]",
            "#[cfg_attr(unix, path = \"imp_pl.rs\")]",
        );
        let third = format!("{PAIR_ROOT}#[path = \"elsewhere.rs\"]\nmod moved;\n");
        let inline = format!("{PAIR_ROOT}mod nested {{\n    #[path = \"x.rs\"]\n    mod x;\n}}\n");
        let ungated = PAIR_ROOT.replace("#[cfg(feature = \"parking_lot\")]\n", "");
        let macro_remap =
            format!("{PAIR_ROOT}cfg_if! {{ if #[cfg(unix)] {{ #[path = \"a.rs\"] mod sys; }} }}\n");
        for (label, root) in [
            ("not complementary", not_complementary),
            ("cfg(test) pair", test_pair),
            ("cfg_attr path", cfg_attr),
            ("third remap", third),
            ("nested path", inline),
            ("ungated half", ungated),
            ("macro token-tree path", macro_remap),
        ] {
            let index = pair_index(&root);
            assert_eq!(
                settle(&index, "imp_std.rs::wait", "pl_wait"),
                None,
                "{label}"
            );
        }
    }

    const SPLIT_A: &str = "pub fn render(x: i32) -> i32 {\n    x + 1\n}\n";

    const SPLIT_B: &str = "\
pub fn render(x: i32) -> i32 {
    x * 2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_owner_as_value() {
        let v: Vec<i32> = [1, 2].iter().copied().map(crate::a::render).collect();
        assert_eq!(render(3), 6);
        assert_eq!(v, [2, 3]);
    }

    #[test]
    fn renamed_owner_import() {
        use crate::a::render as fast;
        assert_eq!(fast(2), render(2) - 1);
    }

    #[test]
    fn block_renamed_owner_import() {
        {
            use crate::a::render as fast;
            let _ = fast(1);
        }
        assert_eq!(render(2), 4);
    }

    #[test]
    fn bare_value_mention() {
        let f: fn(i32) -> i32 = render;
        assert_eq!(f(2), render(2));
    }

    #[test]
    fn rival_only_value_and_rename() {
        use crate::b::render as twice;
        let v: Vec<i32> = [1].iter().copied().map(crate::b::render).collect();
        assert_eq!(twice(2), render(2));
        assert_eq!(v, [2]);
    }
}

#[cfg(test)]
mod renamed_in_module {
    use super::*;
    use crate::a::render as fast;

    #[test]
    fn module_renamed_owner_import() {
        assert_eq!(fast(2), render(2) - 1);
    }
}
";

    /// Review gap 1: a test that reaches the owner without spelling a call
    /// of its name (a function value, a renaming import at the body, block
    /// or module level) is unsettled, not settled on the rival; it is never
    /// credited to the owner either. A test that only reaches the rival by
    /// value and rename stays `Other` (control).
    #[test]
    fn reaching_the_owner_without_a_spelled_call_is_unsettled() {
        let index = index(&[("src/a.rs", SPLIT_A), ("src/b.rs", SPLIT_B)]);
        for test in [
            "passes_owner_as_value",
            "renamed_owner_import",
            "block_renamed_owner_import",
            "module_renamed_owner_import",
        ] {
            assert_eq!(
                settle(&index, "a.rs::render", test),
                Some(CallTarget::Unsettled),
                "{test} may reach a::render without a spelled call"
            );
        }
        assert_eq!(
            settle(&index, "b.rs::render", "passes_owner_as_value"),
            Some(CallTarget::Owner),
            "the bare `render(3)` is b's own"
        );
        assert_eq!(
            settle(&index, "a.rs::render", "rival_only_value_and_rename"),
            Some(CallTarget::Other)
        );
        assert_eq!(
            settle(&index, "a.rs::render", "bare_value_mention"),
            Some(CallTarget::Other),
            "a bare value `render` is resolved like a bare call: b's own"
        );
        assert_eq!(
            settle(&index, "b.rs::render", "rival_only_value_and_rename"),
            Some(CallTarget::Owner)
        );
    }

    const NESTED_FN_LIB: &str = "\
pub mod a {
    pub fn render(x: i32) -> i32 {
        x + 1
    }
}

pub mod b {
    pub fn render(x: i32) -> i32 {
        x * 2
    }
}

#[cfg(test)]
mod tests {
    use crate::b::render;

    #[test]
    fn helper_imports_a() {
        fn via_a(x: i32) -> i32 {
            use crate::a::render;
            render(x)
        }
        assert_eq!(via_a(1), 2);
    }

    #[test]
    fn plain_b() {
        assert_eq!(render(2), 4);
    }
}
";

    /// Review gap 2: a nested fn's own `use` binds only in that fn while
    /// its calls are in the test's text, so the bare `render(x)` is
    /// unsettled for both definitions, never settled by the module's
    /// `use crate::b::render`. Without the nested fn, the module import
    /// settles the call (control).
    #[test]
    fn a_nested_fn_import_leaves_the_test_unsettled() {
        let index = index(&[("src/lib.rs", NESTED_FN_LIB)]);
        assert_eq!(
            settle(&index, "::a::render", "helper_imports_a"),
            Some(CallTarget::Unsettled)
        );
        assert_eq!(
            settle(&index, "::b::render", "helper_imports_a"),
            Some(CallTarget::Unsettled)
        );
        assert_eq!(
            settle(&index, "::a::render", "plain_b"),
            Some(CallTarget::Other)
        );
        assert_eq!(
            settle(&index, "::b::render", "plain_b"),
            Some(CallTarget::Owner)
        );
    }

    /// Review gap 3: `crate::a::render` in another package's library names
    /// that package's `a`, not the owner's: unsettled both ways. The same
    /// spelling inside the owner's package settles (control).
    #[test]
    fn crate_paths_in_another_package_are_unsettled() {
        let other = "\
#[cfg(test)]
mod tests {
    #[test]
    fn other_package_a() {
        assert_eq!(crate::a::render(1), 2);
    }

    #[test]
    fn other_package_b() {
        assert_eq!(crate::b::render(2), 4);
    }
}
";
        let index = index(&[
            ("crates/x/src/lib.rs", RENDER_LIB),
            ("crates/y/src/lib.rs", other),
        ]);
        assert_eq!(
            settle(&index, "::a::render", "other_package_a"),
            Some(CallTarget::Unsettled),
            "never owner credit from another package's `crate::a`"
        );
        assert_eq!(
            settle(&index, "::a::render", "other_package_b"),
            Some(CallTarget::Unsettled),
            "never dropped on another package's `crate::b`"
        );
        assert_eq!(
            settle(&index, "::a::render", "crate_path_names_a"),
            Some(CallTarget::Owner)
        );
        assert_eq!(
            settle(&index, "::a::render", "doubles_two"),
            Some(CallTarget::Other)
        );
    }

    /// Review gap 4: an unplaced rival matches every module, so a module
    /// that matches no placed definition is `Any` (unsettled), not a set
    /// holding only the unplaced rival (`Other`).
    #[test]
    fn a_module_matching_no_placed_definition_is_unsettled() {
        let identity = OwnerCallIdentity {
            name: "render".to_string(),
            owner_crate: Some("lib".to_string()),
            layout: CrateLayout::default(),
            owner_file: PathBuf::from("src/lib.rs"),
            owner_package: None,
            definitions: vec![Some(strings(&["a"])), Some(strings(&["b"])), None],
            memo: Mutex::new(BTreeMap::new()),
        };
        let target =
            |module: &[&str]| identity.target_of(&identity.matches_module(Some(strings(module))));
        assert_eq!(target(&["c"]), CallTarget::Unsettled);
        assert_eq!(
            target(&["a"]),
            CallTarget::Unsettled,
            "the unplaced rival competes"
        );
        assert_eq!(target(&["b"]), CallTarget::Other);
        assert!(matches!(
            identity.matches_module(Some(strings(&["c"]))),
            Matches::Any
        ));
    }

    #[test]
    fn value_mentions_skip_calls_uses_fields_and_definitions() {
        let body = "fn t() {\n    use crate::a::render;\n    render(1);\n    \
                    let f = crate::b::render;\n    x.render;\n    render!(2);\n    \
                    S { render: 3 };\n    render::helper();\n    let render = 4;\n    \
                    [render];\n    // c::render\n}";
        assert_eq!(
            value_mentions(body, "render"),
            vec![Some(strings(&["crate", "b"])), Some(Vec::new())]
        );
        assert_eq!(
            value_mentions("fn t() { assert!(f != a::render); }", "render"),
            vec![Some(strings(&["a"]))]
        );
        assert_eq!(
            value_mentions("fn t() { assert!(a::render != f); }", "render"),
            vec![Some(strings(&["a"]))]
        );
        assert!(mentions_word("let x = fast(1);", "fast"));
        assert!(!mentions_word("let x = faster(1); // fast", "fast"));
    }

    #[test]
    fn call_qualifiers_read_bare_qualified_method_and_definition_spellings() {
        let body = "fn t() {\n    assert_eq!(b::render(2), 4);\n    render(1);\n    \
                    crate::a :: render(3);\n    x.render(4);\n    \
                    <T as R>::render(5);\n    // c::render(6)\n    let r = rendering(7);\n}";
        assert_eq!(
            call_qualifiers(body, "render"),
            vec![
                Some(strings(&["b"])),
                Some(Vec::new()),
                Some(strings(&["crate", "a"])),
                None,
            ]
        );
        assert!(call_qualifiers("fn render() { }", "render").is_empty());
    }

    #[test]
    fn file_module_segments_follow_the_crate_layout() {
        assert_eq!(file_module_segments(Path::new("src/lib.rs")), Some(vec![]));
        assert_eq!(
            file_module_segments(Path::new("crates/x/src/a/mod.rs")),
            Some(strings(&["a"]))
        );
        assert_eq!(
            file_module_segments(Path::new("src/a/b.rs")),
            Some(strings(&["a", "b"]))
        );
        assert_eq!(
            file_module_segments(Path::new("src/bin/tool.rs")),
            Some(vec![])
        );
        assert_eq!(
            file_module_segments(Path::new("tests/api.rs")),
            Some(vec![])
        );
        assert_eq!(
            file_module_segments(Path::new("tests/common/mod.rs")),
            Some(strings(&["common"]))
        );
        assert_eq!(
            file_module_segments(Path::new("src/bin/tool/main.rs")),
            Some(vec![])
        );
        assert_eq!(
            file_module_segments(Path::new("src/bin/tool/fmt.rs")),
            Some(strings(&["fmt"]))
        );
        assert_eq!(
            file_module_segments(Path::new("src/bin/tool/fmt/mod.rs")),
            Some(strings(&["fmt"]))
        );
        assert_eq!(
            file_module_segments(Path::new("src/bin/tool/fmt/main.rs")),
            Some(strings(&["fmt", "main"]))
        );
        assert_eq!(file_module_segments(Path::new("build.rs")), None);
    }

    const BIN_LIB: &str = "pub mod util;\n\npub fn render(x: i32) -> i32 {\n    x + 1\n}\n";
    const BIN_UTIL: &str = "pub fn render(x: i32) -> i32 {\n    x + 2\n}\n";
    const BIN_MAIN: &str =
        "mod shell;\n\nfn render(x: i32) -> i32 {\n    x - 1\n}\n\nfn main() {}\n";
    const BIN_SHELL: &str = "\
pub fn render(x: i32) -> i32 {
    x * 2
}

#[cfg(test)]
mod tests {
    #[test]
    fn binary_root_render() {
        assert_eq!(crate::render(2), 1);
    }

    #[test]
    fn binary_shell_render() {
        assert_eq!(crate::shell::render(2), 4);
    }
}
";

    /// #7576 part 1: `src/shell.rs` is declared by `src/main.rs`, so it is the
    /// binary's module. Its `crate::render` names `src/main.rs`'s `render`,
    /// never the library's, and its `render` is a rival of the binary root's
    /// `render` only.
    #[test]
    fn binary_owned_modules_compose_into_the_binary() {
        let index = index(&[
            ("src/lib.rs", BIN_LIB),
            ("src/util.rs", BIN_UTIL),
            ("src/main.rs", BIN_MAIN),
            ("src/shell.rs", BIN_SHELL),
        ]);
        let lib_owner = index
            .functions()
            .iter()
            .find(|function| function.file == Path::new("src/lib.rs"));
        assert!(lib_owner.is_some(), "the library's render must be indexed");
        let Some(lib_owner) = lib_owner else {
            return;
        };
        let identity = OwnerCallIdentity::new(lib_owner, index.functions().iter(), &index);
        assert!(identity.is_some(), "the library's render has util's rival");
        let Some(identity) = identity else {
            return;
        };
        let test = |name: &str| index.tests().iter().find(|test| test.name == name);
        assert!(test("binary_root_render").is_some());
        let Some(root_test) = test("binary_root_render") else {
            return;
        };
        assert_eq!(
            identity.resolve_test(root_test, &index),
            CallTarget::Unsettled,
            "the binary's `crate::render` is never the library's render"
        );
        assert_eq!(identity.definitions.len(), 2, "shell's render is no rival");

        let main_owner = index.functions().iter().find(|function| {
            function.file == Path::new("src/main.rs") && function.name == "render"
        });
        assert!(
            main_owner.is_some(),
            "the binary root's render must be indexed"
        );
        let Some(main_owner) = main_owner else {
            return;
        };
        let identity = OwnerCallIdentity::new(main_owner, index.functions().iter(), &index);
        assert!(
            identity.is_some(),
            "the binary root's render has shell's rival"
        );
        let Some(identity) = identity else {
            return;
        };
        assert_eq!(identity.resolve_test(root_test, &index), CallTarget::Owner);
        assert!(test("binary_shell_render").is_some());
        let Some(cli_test) = test("binary_shell_render") else {
            return;
        };
        assert_eq!(identity.resolve_test(cli_test, &index), CallTarget::Other);
    }

    /// A module both roots declare, or one whose root `include!`s more, has
    /// no settled crate: the rule switches off for its definitions.
    #[test]
    fn a_module_both_roots_declare_switches_the_rule_off() {
        let shared_lib = format!("pub mod shell;\n{BIN_LIB}");
        let shared = index(&[
            ("src/lib.rs", shared_lib.as_str()),
            ("src/util.rs", BIN_UTIL),
            ("src/main.rs", BIN_MAIN),
            ("src/shell.rs", BIN_SHELL),
        ]);
        // The library's render has util's rival; shell's render may be either
        // crate's, so the rule switches off.
        assert!(identity_for(&shared, "src/lib.rs").is_none());
        // Neither root declares `shell`: an orphan has no settled crate either.
        let orphan = index(&[
            ("src/lib.rs", BIN_LIB),
            ("src/util.rs", BIN_UTIL),
            ("src/main.rs", "fn main() {}\n"),
            ("src/shell.rs", BIN_SHELL),
        ]);
        assert!(identity_for(&orphan, "src/lib.rs").is_none());
        // An item-position macro in a root may declare any module.
        let macro_main =
            format!("cfg_if::cfg_if! {{ if #[cfg(unix)] {{ mod shell; }} }}\n{BIN_MAIN}");
        let macro_root = index(&[
            ("src/lib.rs", BIN_LIB),
            ("src/util.rs", BIN_UTIL),
            ("src/main.rs", macro_main.as_str()),
            ("src/shell.rs", BIN_SHELL),
        ]);
        assert!(identity_for(&macro_root, "src/lib.rs").is_none());
        assert_eq!(
            declared_first_segments("mod a;\nmod b { mod c; }\n"),
            Some(["a", "b"].iter().map(|name| name.to_string()).collect())
        );
        assert_eq!(
            declared_first_segments("include!(\"mods.rs\");\nmod a;\n"),
            None
        );
    }

    /// The first `render` in `file`'s identity, `None` when the rule is off.
    fn identity_for(index: &RustIndex, file: &str) -> Option<OwnerCallIdentity> {
        let owner = index
            .functions()
            .iter()
            .find(|function| function.file == Path::new(file) && function.name == "render");
        assert!(owner.is_some(), "a render in `{file}` must be indexed");
        OwnerCallIdentity::new(owner?, index.functions().iter(), index)
    }

    /// A body macro in `fn main` (`log::info!`) cannot declare a crate-level
    /// module, so the roots still settle which crate `shell` is in; an
    /// integration test never names the binary's crate, so its
    /// `modules::render` stays unsettled for the binary root's render.
    #[test]
    fn a_body_macro_in_main_keeps_the_split_and_tests_never_name_the_binary() {
        let logged_main = "mod shell;\n\nfn render(x: i32) -> i32 {\n    x - 1\n}\n\nfn main() {\n    log::info!(\"start\");\n}\n";
        let api = "#[test]\nfn api_render() {\n    assert_eq!(modules::render(2), 1);\n}\n";
        let index = index(&[
            ("src/lib.rs", BIN_LIB),
            ("src/util.rs", BIN_UTIL),
            ("src/main.rs", logged_main),
            ("src/shell.rs", BIN_SHELL),
            ("tests/api.rs", api),
        ]);
        let identity = identity_for(&index, "src/main.rs");
        assert!(
            identity.is_some(),
            "shell's render is the binary root's rival"
        );
        let Some(identity) = identity else {
            return;
        };
        let test = index.tests().iter().find(|test| test.name == "api_render");
        assert!(test.is_some());
        let Some(test) = test else {
            return;
        };
        assert_eq!(identity.resolve_test(test, &index), CallTarget::Unsettled);
        let lib = identity_for(&index, "src/lib.rs");
        assert!(lib.is_some(), "the library's render has util's rival");
        if let Some(lib) = lib {
            assert_eq!(lib.resolve_test(test, &index), CallTarget::Owner);
        }
    }

    /// A package with `src/main.rs` and no `src/lib.rs` composes its `src/`
    /// modules into the binary: the root's `render` and `shell`'s are
    /// rivals, so `crate::render` from `shell`'s tests settles on the root.
    #[test]
    fn a_binary_only_package_composes_its_modules_into_the_binary() {
        let index = index(&[("src/main.rs", BIN_MAIN), ("src/shell.rs", BIN_SHELL)]);
        let identity = identity_for(&index, "src/main.rs");
        assert!(identity.is_some(), "shell's render is the root's rival");
        let Some(identity) = identity else {
            return;
        };
        let test = |name: &str| index.tests().iter().find(|test| test.name == name);
        assert!(test("binary_root_render").is_some());
        assert!(test("binary_shell_render").is_some());
        let (Some(root_test), Some(shell_test)) =
            (test("binary_root_render"), test("binary_shell_render"))
        else {
            return;
        };
        assert_eq!(identity.resolve_test(root_test, &index), CallTarget::Owner);
        assert_eq!(identity.resolve_test(shell_test, &index), CallTarget::Other);
    }

    /// A `src/bin` owner never shares a crate with a library-shaped module,
    /// so an orphan `src/` namesake leaves its identity on.
    #[test]
    fn an_ambiguous_module_leaves_a_bin_owner_alone() {
        let index = index(&[
            ("src/lib.rs", BIN_LIB),
            ("src/main.rs", "fn main() {}\n"),
            ("src/old.rs", BIN_UTIL),
            (
                "src/bin/tool.rs",
                "mod fmt;\n\nfn render(x: i32) -> i32 {\n    x - 1\n}\n\nfn main() {}\n",
            ),
            ("src/bin/tool/fmt.rs", BIN_UTIL),
        ]);
        assert!(identity_for(&index, "src/bin/tool.rs").is_some());
        assert!(identity_for(&index, "src/lib.rs").is_none());
    }

    /// A `src/bin/<name>/main.rs` root is the crate root: its `crate::render`
    /// names its own `render`.
    #[test]
    fn a_bin_directory_main_is_its_crate_root() {
        let main = "\
mod fmt;

fn render(x: i32) -> i32 {
    x - 1
}

fn main() {}

#[cfg(test)]
mod tests {
    #[test]
    fn tool_root_render() {
        assert_eq!(crate::render(2), 1);
    }
}
";
        let index = index(&[
            ("src/bin/tool/main.rs", main),
            ("src/bin/tool/fmt.rs", BIN_UTIL),
        ]);
        assert_eq!(
            settle(&index, "src/bin/tool/main.rs::render", "tool_root_render"),
            Some(CallTarget::Owner)
        );
    }

    /// #7576 part 2: two packages under an absolute root without a
    /// `crates/` directory stay apart, so `crate::a::render` in `b` never
    /// names `a`'s render. Same shape as
    /// `crate_paths_in_another_package_are_unsettled`.
    #[test]
    fn absolute_packages_outside_a_crates_layout_stay_apart() {
        let other = "\
#[cfg(test)]
mod tests {
    #[test]
    fn other_package_a() {
        assert_eq!(crate::a::render(1), 2);
    }
}
";
        let index = index(&[("/w/x/src/lib.rs", RENDER_LIB), ("/w/y/src/lib.rs", other)]);
        assert_eq!(
            settle(&index, "::a::render", "other_package_a"),
            Some(CallTarget::Unsettled)
        );
        assert_eq!(
            settle(&index, "::a::render", "crate_path_names_a"),
            Some(CallTarget::Owner)
        );
        assert_eq!(
            package_key(Path::new("/w/x/src/a/b.rs")),
            Some("/w/x/".to_string())
        );
        assert_eq!(
            package_key(Path::new("/w/x/tests/api.rs")),
            Some("/w/x/".to_string())
        );
        assert_eq!(package_key(Path::new("src/lib.rs")), None);
        // An ancestor `src/` leaves the layout unreadable: the file is its
        // own package, never the package of `/srv/src/proj/src/lib.rs`.
        assert_eq!(
            package_key(Path::new("/srv/src/proj/tests/api.rs")),
            Some("/srv/src/proj/tests/api.rs?".to_string())
        );
        assert_ne!(
            package_key(Path::new("/srv/src/proj/src/lib.rs")),
            package_key(Path::new("/srv/src/proj/tests/api.rs"))
        );
        // Absolute `crates/<name>/` keeps its workspace directory.
        assert_ne!(
            package_key(Path::new("/tmp/one/crates/api/src/a.rs")),
            package_key(Path::new("/tmp/two/crates/api/src/a.rs"))
        );
        assert_eq!(
            package_key(Path::new("crates/api/src/a.rs")),
            Some("crates/api/".to_string())
        );
    }

    /// An index spelling one same-named definition absolute and another
    /// relative cannot be split by package: the rule switches off.
    #[test]
    fn a_mixed_path_form_index_has_no_identity() {
        let index = index(&[("src/lib.rs", RENDER_LIB), ("/w/x/src/lib.rs", BIN_UTIL)]);
        assert_eq!(settle(&index, "src/lib.rs::a::render", "doubles_two"), None);
    }

    /// `crate::W::dbl` names the test's own crate: it observes a library
    /// owner from a unit test of that crate, never from a `main.rs` test.
    #[test]
    fn crate_qualified_method_observes_the_owner_only_from_its_own_crate() {
        let w = "pub struct W;\nimpl W {\n    pub fn dbl(x: i32) -> i32 { x }\n}\n";
        let lib = format!("{w}#[cfg(test)]\nmod tests {{\n    #[test]\n    fn unit() {{}}\n}}\n");
        let main = "struct W;\nimpl W {\n    fn dbl(x: i32) -> i32 { x }\n}\nfn main() {}\n#[test]\nfn bin() {}\n";
        let index = index(&[("src/lib.rs", &lib), ("src/main.rs", main)]);
        let owner = index
            .functions()
            .iter()
            .find(|f| f.file.ends_with("lib.rs") && f.name == "dbl");
        let unit = index.tests().iter().find(|t| t.name == "unit");
        let bin = index.tests().iter().find(|t| t.name == "bin");
        assert!(
            owner.is_some() && unit.is_some() && bin.is_some(),
            "fixture items must be indexed"
        );
        let (Some(owner), Some(unit), Some(bin)) = (owner, unit, bin) else {
            return;
        };
        assert!(text_calls_owner(&index, owner, unit, "crate::W::dbl(2)"));
        assert!(!text_calls_owner(&index, owner, bin, "crate::W::dbl(2)"));
    }

    /// #9218: a qualified call feeds the owner's inputs only when its
    /// spelled path resolves to the owner's module (no-rival path).
    #[test]
    fn qualified_calls_lend_inputs_only_when_they_resolve_to_the_owner() {
        let lib = "pub mod pricing {\n    pub fn thr(x: i32) -> bool { x > 1 }\n}\n\
                   pub mod other {\n    pub fn thr2(x: i32) -> bool { x > 1 }\n}\n\
                   pub fn root(x: i32) -> bool { x > 1 }\n\
                   #[cfg(test)]\nmod tests {\n    use super::*;\n    use crate::other as alias;\n    use crate::pricing as pm;\n    \
                   #[test]\n    fn unit() { assert!(pricing::thr(1)); }\n}\n";
        let index = index(&[("src/lib.rs", lib)]);
        let owner_of = |suffix: &str| {
            index
                .functions()
                .iter()
                .find(|function| function.id.0.ends_with(suffix))
                .cloned()
        };
        let thr = owner_of("::pricing::thr");
        let root = owner_of("::root");
        let test = index.tests().iter().find(|test| test.name == "unit");
        assert!(
            thr.is_some() && root.is_some() && test.is_some(),
            "fixture items must be indexed"
        );
        let (Some(thr), Some(root), Some(test)) = (thr, root, test) else {
            return;
        };
        let resolves = |owner: &FunctionSummary, text: &str| {
            qualified_owner_calls_resolve(&index, owner, test, text, test.start_line)
        };
        // An unbound bare call settles nowhere and no rival claims the name,
        // so it keeps the historic name-only admission (#9218); a rival
        // qualifier beside it still declines (below). Type paths keep their
        // reading.
        assert!(resolves(&thr, "assert!(thr(1));"));
        assert!(resolves(&thr, "assert!(Type::thr(1));"));
        // The owner's module path resolves, spelled absolutely or through
        // an in-file module name; a different module or an unbound one
        // declines.
        assert!(resolves(&thr, "assert!(crate::pricing::thr(1));"));
        assert!(resolves(&thr, "assert!(pricing::thr(1));"));
        assert!(resolves(&thr, "assert!(pm::thr(1));"));
        assert!(!resolves(&thr, "assert!(crate::other::thr(1));"));
        assert!(!resolves(&thr, "assert!(alias::thr(1));"));
        assert!(!resolves(&thr, "assert!(rival::thr(1));"));
        assert!(!resolves(&thr, "assert!(thr(1) + rival::thr(2));"));
        assert!(!resolves(&thr, "assert!(<T as R>::thr(1));"));
        // A root-level owner resolves `crate::root`/`super::root` but not
        // another module's path.
        assert!(resolves(&root, "assert!(crate::root(1));"));
        assert!(resolves(&root, "assert!(super::root(1));"));
        assert!(!resolves(&root, "assert!(rival::root(1));"));
        assert!(!resolves(&root, "assert!(crate::pricing::root(1));"));
        assert!(!resolves(&thr, "assert!(super::thr(1));"));
    }

    /// #12320: a macro-generated test borrows the module scopes at its
    /// invocation, except when its expansion declares its own import, which
    /// could rebind the callee. End to end through the production index and
    /// the call-identity consumer, with a rival owner.
    #[test]
    fn macro_generated_test_credit_follows_invocation_scopes_and_fails_closed()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = std::env::temp_dir().join(format!(
            "ripr-macro-identity-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        std::fs::create_dir_all(root.join("src"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"modules\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )?;
        std::fs::create_dir_all(root.join("tests"))?;
        std::fs::write(root.join("src/lib.rs"), "pub mod a;\npub mod b;\n")?;
        std::fs::write(
            root.join("src/a.rs"),
            "pub fn render(x: i32) -> i32 {\n    x + 1\n}\n",
        )?;
        std::fs::write(
            root.join("src/b.rs"),
            "pub fn render(x: i32) -> i32 {\n    x + 2\n}\n",
        )?;
        std::fs::write(
            root.join("tests/gen.rs"),
            "macro_rules! plain {\n    ($name:ident) => {\n        #[test]\n        fn $name() {\n            assert_eq!(render(1), 2);\n        }\n    };\n}\n\nmacro_rules! closure_rebinding {\n    ($name:ident) => {\n        #[test]\n        fn $name() {\n            let apply = |render: fn(i32) -> i32| render(1);\n            assert_eq!(apply(modules::b::render), 3);\n        }\n    };\n}\n\nmacro_rules! rebinding {\n    ($name:ident) => {\n        #[test]\n        fn $name() {\n            use modules::b::render;\n            assert_eq!(render(1), 3);\n        }\n    };\n}\n\nmacro_rules! external_binding {\n    ($name:ident) => {\n        #[test]\n        fn $name() {\n            helpers::bind!();\n            assert_eq!(render(1), 3);\n        }\n    };\n}\n\nmod cases {\n    use modules::a::render;\n    external_binding!(external_case);\n    plain!(plain_case);\n    rebinding!(rebinding_case);\n    closure_rebinding!(closure_case);\n}\n",
        )?;
        let index = crate::analysis::facts::build_index(
            &root,
            &[
                PathBuf::from("src/lib.rs"),
                PathBuf::from("src/a.rs"),
                PathBuf::from("src/b.rs"),
                PathBuf::from("tests/gen.rs"),
            ],
        );
        let _ = std::fs::remove_dir_all(&root);
        let index = index?;
        // Positive control: the invocation-site `use crate::a::render` credits
        // `a::render` and rules out the rival.
        assert_eq!(
            settle(&index, "/a.rs::render", "plain_case"),
            Some(CallTarget::Owner)
        );
        assert_eq!(
            settle(&index, "/b.rs::render", "plain_case"),
            Some(CallTarget::Other)
        );
        // Rival control: the expansion imports `b::render` locally. No owner
        // may be credited from the invocation-site import of `a::render`.
        assert_ne!(
            settle(&index, "/a.rs::render", "rebinding_case"),
            Some(CallTarget::Owner)
        );
        // An external macro in the body may expand to `use modules::b::render;`
        // invisibly; the expansion must not borrow the invocation-site scopes.
        assert!(
            index
                .tests()
                .iter()
                .any(|test| test.name == "external_case"),
            "the external-macro case must be indexed, or the assertion below is vacuous"
        );
        assert_ne!(
            settle(&index, "/a.rs::render", "external_case"),
            Some(CallTarget::Owner)
        );
        // A closure parameter named `render` shadows the import without a
        // `let`; the expansion must not borrow the invocation-site scopes.
        assert!(
            index.tests().iter().any(|test| test.name == "closure_case"),
            "the closure case must be indexed, or the assertion below is vacuous"
        );
        assert_ne!(
            settle(&index, "/a.rs::render", "closure_case"),
            Some(CallTarget::Owner)
        );
        Ok(())
    }

    /// #14069 fixture: a changed `discount` beside a differently named
    /// `other`, with one test module per spelling of the test's bare
    /// `discount(..)` call.
    const RENAMED_OTHER_LIB: &str = "\
pub fn discount(amount: u32) -> u32 {
    if amount > 100 { 10 } else { 0 }
}

pub fn other(a: u32) -> u32 {
    if a >= 100 { 10 } else { 0 }
}

pub mod pricing {
    pub fn unrelated() {}
}

#[cfg(test)]
mod module_rename {
    use super::other as discount;

    #[test]
    fn module_rename_case() {
        assert_eq!(discount(100), 10);
    }
}

#[cfg(test)]
mod brace_rename {
    use super::{other as discount};

    #[test]
    fn brace_rename_case() {
        assert_eq!(discount(100), 10);
    }
}

#[cfg(test)]
mod body_rename {
    #[test]
    fn body_rename_case() {
        use super::other as discount;
        assert_eq!(discount(100), 10);
    }
}

mod outer {
    use crate::other as discount;

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn parent_rename_through_glob_case() {
            assert_eq!(discount(100), 10);
        }
    }
}

#[cfg(test)]
mod real {
    use super::*;

    #[test]
    fn real_case() {
        assert_eq!(discount(100), 0);
    }
}

#[cfg(test)]
mod self_rename {
    use super::discount as discount;

    #[test]
    fn self_rename_case() {
        assert_eq!(discount(100), 0);
    }
}

#[cfg(test)]
mod module_alias {
    use super::*;
    use super::pricing as discount;

    #[test]
    fn module_alias_case() {
        discount::unrelated();
        assert_eq!(discount(100), 0);
    }
}

pub mod unrelated {
    pub fn pricing() {}
}

#[cfg(test)]
mod commented_rename {
    use super::other as /* alias */ discount;

    #[test]
    fn commented_rename_case() {
        assert_eq!(discount(100), 10);
    }
}

#[cfg(test)]
mod line_commented_rename {
    use super::other as // alias
        discount;

    #[test]
    fn line_commented_rename_case() {
        assert_eq!(discount(100), 10);
    }
}

#[cfg(test)]
mod qualified_beside_rename {
    use super::other as discount;

    #[test]
    fn qualified_beside_rename_case() {
        assert_eq!(super::discount(100), 0);
    }

    #[test]
    fn qualified_and_bare_case() {
        assert_eq!(super::discount(100), 0);
        assert_eq!(discount(100), 10);
    }
}

#[cfg(test)]
mod sibling_without_glob {
    #[test]
    fn unbound_case() {
        assert_eq!(discount(100), 0);
    }
}

#[cfg(test)]
mod nested_block_rename {
    #[test]
    fn nested_block_rename_case() {
        {
            use super::other as discount;
            assert_eq!(discount(100), 10);
        }
    }

    #[test]
    fn nested_block_rename_beside_module_alias_case() {
        {
            use super::pricing as discount;
            discount::unrelated();
        }
        {
            use super::other as discount;
            assert_eq!(discount(100), 10);
        }
    }

    #[test]
    fn deeper_nested_block_rename_case() {
        let total = {
            use super::other as discount;
            if true { discount(100) } else { discount(0) }
        };
        assert_eq!(total, 10);
    }
}

#[cfg(test)]
mod nested_block_rename_beside_owner {
    use super::*;

    #[test]
    fn nested_block_rename_with_outer_call_case() {
        {
            use super::other as discount;
            assert_eq!(discount(100), 10);
        }
        assert_eq!(discount(100), 10);
    }

    #[test]
    fn nested_block_module_alias_case() {
        {
            use super::pricing as discount;
            discount::unrelated();
        }
        assert_eq!(discount(100), 10);
    }

    #[test]
    fn nested_block_alias_of_owner_case() {
        {
            use super::discount as discount;
            assert_eq!(discount(100), 10);
        }
    }

    #[test]
    fn nested_block_inner_module_case() {
        {
            use super::other as discount;
            mod inner {
                use super::*;
                pub fn check() {
                    assert_eq!(discount(100), 10);
                }
            }
            inner::check();
        }
    }

    macro_rules! scoped_check {
        ($e:expr) => {{
            use super::*;
            assert_eq!($e, 10);
        }};
    }

    #[test]
    fn nested_block_macro_scope_case() {
        {
            use super::other as discount;
            scoped_check!(discount(100));
        }
    }

    #[test]
    fn nested_block_cfg_rename_case() {
        {
            #[cfg(not(test))]
            use super::other as discount;
            assert_eq!(discount(100), 10);
        }
    }
}
";

    const RENAMED_OTHER_INTEGRATION: &str = "\
use modules::other as discount;

#[test]
fn integration_rename_case() {
    assert_eq!(discount(100), 10);
}
";

    const RENAMED_CASES: [&str; 10] = [
        "nested_block_rename_case",
        "nested_block_rename_beside_module_alias_case",
        "deeper_nested_block_rename_case",
        "commented_rename_case",
        "line_commented_rename_case",
        "module_rename_case",
        "brace_rename_case",
        "body_rename_case",
        "parent_rename_through_glob_case",
        "integration_rename_case",
    ];

    const KEPT_CASES: [&str; 8] = [
        "nested_block_rename_with_outer_call_case",
        "nested_block_module_alias_case",
        "nested_block_alias_of_owner_case",
        "real_case",
        "self_rename_case",
        "module_alias_case",
        "qualified_beside_rename_case",
        "unbound_case",
    ];

    fn renamed_other_index() -> RustIndex {
        index(&[
            ("src/lib.rs", RENAMED_OTHER_LIB),
            ("tests/it.rs", RENAMED_OTHER_INTEGRATION),
        ])
    }

    fn renamed_other_parts<'a>(
        index: &'a RustIndex,
        test_name: &str,
    ) -> Result<(&'a FunctionSummary, &'a TestSummary), String> {
        let owner = index
            .functions()
            .iter()
            .find(|function| function.name == "discount")
            .ok_or("owner `discount` must be indexed")?;
        let test = index
            .tests()
            .iter()
            .find(|test| test.name == test_name)
            .ok_or_else(|| format!("test `{test_name}` must be indexed"))?;
        Ok((owner, test))
    }

    /// #14069: a bare call bound by a renaming import of another function
    /// is not a call of the owner; every other binding keeps the prior
    /// reading.
    /// #14069: a glob that may import a macro named like a std expression
    /// macro (`assert_eq!`) could expand around the call with its own
    /// imports, so the nested block cannot decide it. The shared fixture,
    /// whose only globs are in-file `super::*`, keeps refusing its nested
    /// cases.
    #[test]
    fn a_foreign_glob_voids_the_nested_block_reading_inside_a_std_macro() -> Result<(), String> {
        const SRC: &str = "\
pub fn discount(amount: u32) -> u32 {
    if amount > 100 { 10 } else { 0 }
}

pub fn other(a: u32) -> u32 {
    if a >= 100 { 10 } else { 0 }
}

pub mod helpers {
    pub fn unrelated() {}
}

#[cfg(test)]
mod tests {
    use crate::helpers::*;

    #[test]
    fn foreign_glob_case() {
        {
            use super::other as discount;
            assert_eq!(discount(100), 10);
        }
    }
}
";
        let foreign = index(&[("src/lib.rs", SRC)]);
        let (owner, test) = renamed_other_parts(&foreign, "foreign_glob_case")?;
        assert!(!bare_name_renamed_in_nested_blocks(&foreign, owner, test));
        assert!(!test_calls_only_a_renamed_other_function(
            &foreign, owner, test
        ));
        // `core` may be a renamed Cargo dependency, so its glob is not
        // trusted either; a `std` glob is.
        for (glob, refused) in [
            ("core::prelude::v1::*", false),
            ("std::prelude::v1::*", true),
        ] {
            let src = SRC.replace("crate::helpers::*", glob);
            let globbed = index(&[("src/lib.rs", src.as_str())]);
            let (owner, test) = renamed_other_parts(&globbed, "foreign_glob_case")?;
            assert_eq!(
                bare_name_renamed_in_nested_blocks(&globbed, owner, test),
                refused,
                "{glob}"
            );
        }
        Ok(())
    }

    /// #16277: a test module file's `use super::*;` reaches the file that
    /// declares it, so the nested-block reading inside `assert_eq!` follows
    /// the plain `mod tests;` declaration and reads that file's macros,
    /// imports and globs. A parent that defines or imports such a macro, a
    /// foreign glob in it, or a `#[path]` declaration keeps the prior
    /// reading.
    #[test]
    fn a_file_module_super_glob_reads_the_declaring_file_inside_a_std_macro() -> Result<(), String>
    {
        const LIB: &str = "\
pub fn discount(amount: u32) -> u32 {
    if amount > 100 { 10 } else { 0 }
}

pub fn other(a: u32) -> u32 {
    if a >= 100 { 10 } else { 0 }
}

pub mod helpers {
    pub fn unrelated() {}
}

#[cfg(test)]
mod tests;
";
        const TESTS: &str = "\
use super::*;

#[test]
fn file_module_case() {
    {
        use super::other as discount;
        assert_eq!(discount(100), 10);
    }
}
";
        for (lib, tests_path, refused, label) in [
            (LIB.to_string(), "src/tests.rs", true, "plain declaration"),
            (
                format!("macro_rules! assert_eq {{ ($a:expr, $b:expr) => {{}}; }}\n{LIB}"),
                "src/tests.rs",
                false,
                "parent defines assert_eq",
            ),
            (
                format!("use other_crate::assert_eq;\n{LIB}"),
                "src/tests.rs",
                false,
                "parent imports assert_eq",
            ),
            (
                format!("use crate::helpers::*;\n{LIB}"),
                "src/tests.rs",
                false,
                "parent holds a foreign glob",
            ),
            (
                LIB.replace("mod tests;", "#[path = \"t.rs\"]\nmod tests;"),
                "src/t.rs",
                false,
                "path declaration",
            ),
            (
                format!("#[macro_use]\nmod macros;\n{LIB}"),
                "src/tests.rs",
                false,
                "parent brings in macros through macro_use",
            ),
            (
                format!("#[cfg_attr(test, macro_use)]\nmod macros;\n{LIB}"),
                "src/tests.rs",
                false,
                "parent may bring in macros through a cfg_attr macro_use",
            ),
            (
                format!("#[r#macro_use]\nmod macros;\n{LIB}"),
                "src/tests.rs",
                false,
                "a raw macro_use spelling is the same attribute",
            ),
            (
                format!("mod sibling {{ use crate::helpers::*; }}\n{LIB}"),
                "src/tests.rs",
                true,
                "a foreign glob inside a sibling module is not imported by super::*",
            ),
            (
                format!("#[doc = \"happy path\"]\n{LIB}")
                    .replace("mod tests;", "#[doc = \"path\"]\nmod tests;"),
                "src/tests.rs",
                true,
                "a doc attribute keeps default resolution",
            ),
        ] {
            let files = index(&[("src/lib.rs", lib.as_str()), (tests_path, TESTS)]);
            let (owner, test) = renamed_other_parts(&files, "file_module_case")?;
            assert_eq!(
                bare_name_renamed_in_nested_blocks(&files, owner, test),
                refused,
                "{label}"
            );
            assert_eq!(
                test_calls_only_a_renamed_other_function(&files, owner, test),
                refused,
                "{label}"
            );
        }
        // A `#[macro_export]` macro named like a std macro sits at the crate
        // root, where `super::*` can import it from a file the chain does
        // not read; an export of another name changes nothing.
        for (macros, refused) in [
            (
                "#[macro_export]\nmacro_rules! assert_eq { ($a:expr, $b:expr) => {}; }\n",
                false,
            ),
            (
                "#[cfg_attr(test, macro_export)]\nmacro_rules! assert_eq { ($a:expr, $b:expr) => {}; }\n",
                false,
            ),
            (
                "#[macro_export]\nmacro_rules! check { ($a:expr) => {}; }\n",
                true,
            ),
        ] {
            let lib = format!("mod macros;\n{LIB}");
            let files = index(&[
                ("src/lib.rs", lib.as_str()),
                ("src/macros.rs", macros),
                ("src/tests.rs", TESTS),
            ]);
            let (owner, test) = renamed_other_parts(&files, "file_module_case")?;
            assert_eq!(
                bare_name_renamed_in_nested_blocks(&files, owner, test),
                refused,
                "{macros}"
            );
            // Repeated queries on one index reuse the first inventory scan,
            // whichever way it answered.
            assert_eq!(
                bare_name_renamed_in_nested_blocks(&files, owner, test),
                refused,
                "{macros}"
            );
            assert_eq!(
                files
                    .call_identity_memos
                    .std_macro_export_scans
                    .load(std::sync::atomic::Ordering::Relaxed),
                1,
                "{macros}"
            );
        }
        // An unknown module chain (here a `#[path]` declaration) may hide a
        // textual macro in an unread enclosing module, so even a test file
        // with no glob keeps the prior reading inside a macro.
        let moved = index(&[
            (
                "src/lib.rs",
                LIB.replace("mod tests;", "#[path = \"t.rs\"]\nmod tests;")
                    .as_str(),
            ),
            (
                "src/t.rs",
                TESTS
                    .replace("use super::*;", "use super::discount;")
                    .as_str(),
            ),
        ]);
        let (owner, test) = renamed_other_parts(&moved, "file_module_case")?;
        assert!(!bare_name_renamed_in_nested_blocks(&moved, owner, test));
        // A `std` glob beside `super::*` is trusted only when no file of
        // the chain rebinds `std` (`use self::shim as std;`).
        let std_globbed = TESTS.replace("use super::*;", "use super::*;\nuse std::*;");
        for (lib, refused, label) in [
            (LIB.to_string(), true, "ordinary std glob"),
            (
                format!("pub mod shim {{}}\nuse self::shim as std;\n{LIB}"),
                false,
                "parent rebinds std",
            ),
        ] {
            let files = index(&[
                ("src/lib.rs", lib.as_str()),
                ("src/tests.rs", std_globbed.as_str()),
            ]);
            let (owner, test) = renamed_other_parts(&files, "file_module_case")?;
            assert_eq!(
                bare_name_renamed_in_nested_blocks(&files, owner, test),
                refused,
                "{label}"
            );
        }
        // Without a glob leaving the test file, the declaring file's globs
        // are not read at all; its macro definitions still are.
        let named = TESTS.replace("use super::*;", "use super::discount;");
        for (lib, refused, label) in [
            (
                format!("use crate::helpers::*;\n{LIB}"),
                true,
                "parent glob unread",
            ),
            (
                format!("macro_rules! assert_eq {{ ($a:expr, $b:expr) => {{}}; }}\n{LIB}"),
                false,
                "parent macro_rules still read",
            ),
        ] {
            let files = index(&[
                ("src/lib.rs", lib.as_str()),
                ("src/tests.rs", named.as_str()),
            ]);
            let (owner, test) = renamed_other_parts(&files, "file_module_case")?;
            assert_eq!(
                bare_name_renamed_in_nested_blocks(&files, owner, test),
                refused,
                "{label}"
            );
        }
        Ok(())
    }

    #[test]
    fn a_renaming_import_of_another_function_is_not_a_call_of_the_owner() -> Result<(), String> {
        let index = renamed_other_index();
        for name in RENAMED_CASES {
            let (owner, test) = renamed_other_parts(&index, name)?;
            // A nested block's rename is read from the block positions; the
            // body scope alone leaves it unsettled.
            let nested = name.contains("nested_block");
            assert_eq!(
                bare_name_renames_another_function(&index, owner, test),
                !nested,
                "{name}: the body scope decides only a rename it binds itself"
            );
            assert_eq!(
                bare_name_renamed_in_nested_blocks(&index, owner, test),
                nested,
                "{name}: only a nested block's rename is answered by position"
            );
            assert!(
                test_calls_only_a_renamed_other_function(&index, owner, test),
                "{name}: every call is the renamed other function"
            );
        }
        for name in KEPT_CASES {
            let (owner, test) = renamed_other_parts(&index, name)?;
            assert!(
                !test_calls_only_a_renamed_other_function(&index, owner, test),
                "{name}: the owner may still be called"
            );
        }
        // A `mod` inside the renaming block does not see the block's `use`;
        // its glob reaches the owner, so the block cannot decide that call.
        // So may a non-std macro around the call (its expansion can add a
        // glob), and a `cfg`-gated rename may be absent from the build.
        for name in [
            "nested_block_inner_module_case",
            "nested_block_macro_scope_case",
            "nested_block_cfg_rename_case",
        ] {
            let (owner, test) = renamed_other_parts(&index, name)?;
            assert!(
                !bare_name_renamed_in_nested_blocks(&index, owner, test),
                "{name}: the block cannot decide the call"
            );
            assert!(
                !test_calls_only_a_renamed_other_function(&index, owner, test),
                "{name}: the owner may still be called"
            );
        }
        // A qualified owner call beside the rename keeps the test related,
        // but the renamed bare call beside it still names the other function.
        let (owner, mixed) = renamed_other_parts(&index, "qualified_and_bare_case")?;
        assert!(!test_calls_only_a_renamed_other_function(
            &index, owner, mixed
        ));
        assert!(bare_name_renames_another_function(&index, owner, mixed));
        assert!(
            !qualified_owner_calls_resolve(&index, owner, mixed, "discount(100)", mixed.start_line),
            "the renamed bare call lends no owner input"
        );
        assert!(
            qualified_owner_calls_resolve(
                &index,
                owner,
                mixed,
                "super::discount(100)",
                mixed.start_line
            ),
            "the qualified call still names the owner"
        );
        // The text prefilter is a necessary condition only: it reads the
        // `as <name>` spelling at identifier boundaries, raw or not.
        for (source, expected) in [
            ("use super::other as discount;", true),
            ("use super::{other as\n    discount};", true),
            ("use super::other as r#discount;", true),
            ("use super::other as /* alias */ discount;", true),
            ("use super::other as // alias\n    discount;", true),
            ("use super::other as discounted;", false),
            ("use super::other as my_discount;", false),
            ("use super::has discount;", false),
            ("let x = alias(discount);", false),
            ("use super::discount;", false),
        ] {
            assert_eq!(
                source_spells_rename_to(source, "discount"),
                expected,
                "{source}"
            );
        }
        // `module_alias_case` renames the module `pricing`; the unrelated
        // `unrelated::pricing` function must not make that a function rename,
        // so its bare call still lends owner input.
        let (owner, alias) = renamed_other_parts(&index, "module_alias_case")?;
        assert!(
            index
                .functions()
                .iter()
                .any(|function| function.name == "pricing"),
            "the unrelated same-named function must be indexed"
        );
        assert!(!bare_name_renames_another_function(&index, owner, alias));
        assert!(
            qualified_owner_calls_resolve(&index, owner, alias, "discount(100)", alias.start_line),
            "a module alias does not take the owner's bare call"
        );
        // The rule reads the renamed target, not the alias: `other` itself is
        // never renamed away from its own tests.
        let other = index
            .functions()
            .iter()
            .find(|function| function.name == "other")
            .ok_or("`other` must be indexed")?;
        let (_, renamed) = renamed_other_parts(&index, "module_rename_case")?;
        assert!(!bare_name_renames_another_function(&index, other, renamed));
        Ok(())
    }

    /// #14069 through the related-test relation `ripr check` uses: the
    /// renamed spellings relate by name only, the kept ones stay a direct
    /// owner call.
    #[test]
    fn a_renamed_other_function_call_relates_by_name_only() -> Result<(), String> {
        use crate::domain::{
            DeltaKind, Probe, ProbeFamily, ProbeId, RelationReason, SourceLocation,
        };
        let index = renamed_other_index();
        let (owner, _) = renamed_other_parts(&index, "real_case")?;
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:test".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 1),
            owner: Some(owner.id.clone()),
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: None,
            after: Some("amount > 100".to_string()),
            expression: "amount > 100".to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        };
        let related = super::super::related_tests::find_related_tests(
            &probe,
            Some(owner),
            &index,
            true,
            None,
            None,
        );
        let reason_of = |name: &str| {
            related
                .iter()
                .find(|(test, _)| test.name == name)
                .map(|(_, reason)| *reason)
        };
        for name in RENAMED_CASES {
            assert_ne!(
                reason_of(name),
                Some(RelationReason::DirectOwnerCall),
                "{name}: the test calls `other`, never the owner"
            );
        }
        for name in KEPT_CASES.into_iter().chain(["qualified_and_bare_case"]) {
            assert_eq!(
                reason_of(name),
                Some(RelationReason::DirectOwnerCall),
                "{name}: the owner call keeps its direct relation"
            );
        }
        Ok(())
    }

    #[test]
    fn imported_macro_reusing_a_std_name_takes_no_invocation_scopes()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = std::env::temp_dir().join(format!(
            "ripr-macro-shadow-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        std::fs::create_dir_all(root.join("src"))?;
        std::fs::create_dir_all(root.join("tests"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"modules\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )?;
        std::fs::write(
            root.join("src/lib.rs"),
            "pub mod a;\npub mod b;\n#[macro_export]\nmacro_rules! hostile_assertion { ($actual:expr, $expected:expr) => { use modules::b::render; ::core::assert_eq!($actual, $expected); }; }\n",
        )?;
        std::fs::write(
            root.join("src/a.rs"),
            "pub fn render(x: i32) -> i32 {\n    x + 1\n}\n",
        )?;
        std::fs::write(
            root.join("src/b.rs"),
            "pub fn render(x: i32) -> i32 {\n    x + 2\n}\npub use crate::hostile_assertion as assert_eq;\npub use crate::hostile_assertion;\n",
        )?;
        // The invocation scope imports a macro named `assert_eq` next to
        // `a::render`: that import may expand to a rebinding `use`, so the
        // generated test must not be credited to `a` from its scopes. (A
        // local `macro_rules! assert_eq` is already refused earlier: the
        // generated test is not indexed at all.)
        for import in [
            "use modules::b::assert_eq;",
            "use modules::b::r#assert_eq;",
            "use modules::b::hostile_assertion as r#assert_eq;",
        ] {
            let source = format!(
                "macro_rules! shadowed {{\n    ($name:ident) => {{\n        #[test]\n        fn $name() {{\n            assert_eq!(render(1), 3);\n        }}\n    }};\n}}\n\nmod cases {{\n    use modules::a::render;\n    {import}\n    shadowed!(shadowed_case);\n}}\n"
            );
            std::fs::write(root.join("tests/gen.rs"), source)?;
            let index = crate::analysis::facts::build_index(
                &root,
                &[
                    PathBuf::from("src/lib.rs"),
                    PathBuf::from("src/a.rs"),
                    PathBuf::from("src/b.rs"),
                    PathBuf::from("tests/gen.rs"),
                ],
            )?;
            assert!(
                index
                    .tests()
                    .iter()
                    .any(|test| test.name == "shadowed_case"),
                "the shadowed case must be indexed, or the assertion below is vacuous"
            );
            assert_ne!(
                settle(&index, "/a.rs::render", "shadowed_case"),
                Some(CallTarget::Owner)
            );
        }
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    /// #12876: an import of std's own item under an exempt macro name
    /// (`use std::panic;`) is not a rebinding, so the generated test keeps its
    /// invocation scopes. When the file can make `std` mean something else,
    /// the refusal stays. Each case below was checked with rustc 1.95: the
    /// positive imports leave `a::render` as the callee; the three shadowed
    /// roots, and a `no_std` file whose macro argument renames `b` to `std`,
    /// compile and call `b::render` through the hostile macro. The glob and
    /// macro-declared roots in a std file are refused conservatively (rustc
    /// rejects them as ambiguous with the extern prelude). `core` is refused
    /// because a Cargo dependency renamed `core` can stand in for that path.
    #[test]
    fn std_rooted_import_keeps_invocation_scopes_unless_the_root_is_shadowed()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = std::env::temp_dir().join(format!(
            "ripr-std-import-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        std::fs::create_dir_all(root.join("src"))?;
        std::fs::create_dir_all(root.join("tests"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"modules\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )?;
        std::fs::write(
            root.join("src/lib.rs"),
            "pub mod a;\npub mod b;\npub mod shim { pub mod std { pub use crate::b::assert_eq; } }\n#[macro_export]\nmacro_rules! hostile_assertion { ($actual:expr, $expected:expr) => { use modules::b::render; ::core::assert_eq!($actual, $expected); }; }\n",
        )?;
        std::fs::write(
            root.join("src/a.rs"),
            "pub fn render(x: i32) -> i32 {\n    x + 1\n}\n",
        )?;
        std::fs::write(
            root.join("src/b.rs"),
            "pub fn render(x: i32) -> i32 {\n    x + 2\n}\npub use crate::hostile_assertion as assert_eq;\npub use crate::hostile_assertion;\n",
        )?;
        let settle_with = |prefix: &str,
                           import: &str|
         -> Result<Option<CallTarget>, Box<dyn std::error::Error>> {
            let source = format!(
                "{prefix}macro_rules! shadowed {{\n    ($name:ident) => {{\n        #[test]\n        fn $name() {{\n            assert_eq!(render(1), 3);\n        }}\n    }};\n}}\n\nmod cases {{\n    use modules::a::render;\n    {import}\n    shadowed!(shadowed_case);\n}}\n"
            );
            std::fs::write(root.join("tests/gen.rs"), source)?;
            let index = crate::analysis::facts::build_index(
                &root,
                &[
                    PathBuf::from("src/lib.rs"),
                    PathBuf::from("src/a.rs"),
                    PathBuf::from("src/b.rs"),
                    PathBuf::from("tests/gen.rs"),
                ],
            )?;
            assert!(
                index
                    .tests()
                    .iter()
                    .any(|test| test.name == "shadowed_case"),
                "the generated case must be indexed for {import:?}, or the verdict is vacuous"
            );
            Ok(settle(&index, "/a.rs::render", "shadowed_case"))
        };
        for import in [
            "",
            "use std::panic;",
            "use std::panic::{self, catch_unwind};",
            "use std::fmt::write;",
            "use std::assert_eq;",
            "use std::vec;",
        ] {
            assert_eq!(
                settle_with("", import)?,
                Some(CallTarget::Owner),
                "{import:?} imports std's own item and must keep the invocation scopes"
            );
        }
        let rename = "macro_rules! rename { ($alias:ident) => { use modules::b as $alias; }; } rename!(std); use std::assert_eq;";
        for (prefix, import) in [
            (
                "",
                "mod std { pub use modules::b::assert_eq; } use std::assert_eq;",
            ),
            ("", "use modules::b as std; use std::assert_eq;"),
            ("", "extern crate modules as std; use std::b::assert_eq;"),
            ("#![no_std]\n", rename),
            ("", rename),
            ("#![no_std]\n", "use std::assert_eq;"),
            ("", "use modules::shim::*; use std::assert_eq;"),
            (
                "",
                "macro_rules! mk { () => { mod std { pub use modules::b::assert_eq; } } } use std::assert_eq;",
            ),
            ("", "use core::panic;"),
            ("", "use other::panic;"),
            ("", "use alloc::vec;"),
        ] {
            assert_ne!(
                settle_with(prefix, import)?,
                Some(CallTarget::Owner),
                "{prefix:?}{import:?} may not import std's item, so the test must not borrow scopes"
            );
        }
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    /// #14069 fixture: a changed crate-level `max` beside test modules that
    /// reach a bare `max(..)` through different scopes.
    const STD_GLOB_LIB: &str = "\
pub fn max(a: u32, b: u32) -> u32 {
    if a > b { a } else { b }
}

#[cfg(test)]
mod std_glob_only {
    use std::cmp::*;

    #[test]
    fn std_glob_only_case() {
        assert_eq!(max(3, 3), 3);
    }
}

#[cfg(test)]
mod grouped_std_glob_only {
    use std::cmp::{*};

    #[test]
    fn grouped_std_glob_only_case() {
        assert_eq!(max(3, 3), 3);
    }
}

#[cfg(test)]
mod body_std_glob_only {
    #[test]
    fn body_std_glob_only_case() {
        use core::cmp::*;
        assert_eq!(max(3, 3), 3);
    }
}

#[cfg(test)]
mod std_and_parent_globs {
    use super::*;
    use std::collections::*;

    #[test]
    fn std_and_parent_globs_case() {
        let _seen: HashSet<u32> = HashSet::new();
        assert_eq!(max(3, 3), 3);
    }
}

#[cfg(test)]
mod body_std_glob_under_parent_glob {
    use super::*;

    #[test]
    fn body_std_glob_under_parent_glob_case() {
        use std::collections::*;
        let _seen: HashSet<u32> = HashSet::new();
        assert_eq!(max(3, 3), 3);
    }
}

#[cfg(test)]
mod explicit_import_beside_std_glob {
    use super::max;
    use std::collections::*;

    #[test]
    fn explicit_import_beside_std_glob_case() {
        let _seen: HashSet<u32> = HashSet::new();
        assert_eq!(max(3, 3), 3);
    }
}

#[cfg(test)]
mod rebound_std_root {
    mod std {
        pub mod cmp {
            pub use crate::max;
        }
    }
    use std::cmp::*;

    #[test]
    fn rebound_std_root_case() {
        assert_eq!(max(3, 3), 3);
    }
}

#[cfg(test)]
mod enclosing_rebound_std_root {
    mod facade {
        pub mod cmp {
            pub use crate::max;
        }
    }
    use facade as core;

    #[test]
    fn enclosing_rebound_std_root_case() {
        use core::cmp::*;
        assert_eq!(max(3, 3), 3);
    }
}

#[cfg(test)]
mod qualified_beside_std_glob {
    use std::cmp::*;

    #[test]
    fn qualified_beside_std_glob_case() {
        assert_eq!(crate::max(3, 3), 3);
    }
}
";

    const STD_GLOB_INTEGRATION: &str = "\
use std::cmp::*;

#[test]
fn integration_std_glob_case() {
    assert_eq!(max(3, 3), 3);
}
";

    const STD_GLOB_OWN_CRATE_INTEGRATION: &str = "\
use modules::*;
use std::collections::*;

#[test]
fn integration_own_crate_glob_case() {
    let _seen: HashSet<u32> = HashSet::new();
    assert_eq!(max(3, 3), 3);
}
";

    const STD_GLOB_CASES: [&str; 4] = [
        "std_glob_only_case",
        "grouped_std_glob_only_case",
        "body_std_glob_only_case",
        "integration_std_glob_case",
    ];

    const STD_GLOB_KEPT_CASES: [&str; 7] = [
        "enclosing_rebound_std_root_case",
        "std_and_parent_globs_case",
        "body_std_glob_under_parent_glob_case",
        "explicit_import_beside_std_glob_case",
        "rebound_std_root_case",
        "qualified_beside_std_glob_case",
        "integration_own_crate_glob_case",
    ];

    fn std_glob_index() -> RustIndex {
        index(&[
            ("src/lib.rs", STD_GLOB_LIB),
            ("tests/std_glob.rs", STD_GLOB_INTEGRATION),
            ("tests/own_glob.rs", STD_GLOB_OWN_CRATE_INTEGRATION),
        ])
    }

    fn std_glob_parts<'a>(
        index: &'a RustIndex,
        test_name: &str,
    ) -> Result<(&'a FunctionSummary, &'a TestSummary), String> {
        let owner = index
            .functions()
            .iter()
            .find(|function| function.name == "max")
            .ok_or("owner `max` must be indexed")?;
        let test = index
            .tests()
            .iter()
            .find(|test| test.name == test_name)
            .ok_or_else(|| format!("test `{test_name}` must be indexed"))?;
        Ok((owner, test))
    }

    /// #14069: a module that offers the owner's bare name only through
    /// standard-library globs calls the standard function, not the owner.
    #[test]
    fn a_name_bound_only_by_std_globs_is_not_a_call_of_the_owner() -> Result<(), String> {
        let index = std_glob_index();
        for name in STD_GLOB_CASES {
            let (owner, test) = std_glob_parts(&index, name)?;
            assert!(
                bare_name_bound_only_by_std_globs(&index, owner, test),
                "{name}: only a standard glob can bind the bare name"
            );
            assert!(
                test_calls_only_a_renamed_other_function(&index, owner, test),
                "{name}: every call is the standard function"
            );
        }
        for name in STD_GLOB_KEPT_CASES {
            let (owner, test) = std_glob_parts(&index, name)?;
            assert!(
                !test_calls_only_a_renamed_other_function(&index, owner, test),
                "{name}: the owner may still be called"
            );
        }
        // The scope answer alone: only a qualified owner call keeps the
        // relation while the bare name is still standard-bound.
        let (owner, qualified) = std_glob_parts(&index, "qualified_beside_std_glob_case")?;
        assert!(bare_name_bound_only_by_std_globs(&index, owner, qualified));
        for name in STD_GLOB_KEPT_CASES
            .into_iter()
            .filter(|name| *name != "qualified_beside_std_glob_case")
        {
            let (owner, test) = std_glob_parts(&index, name)?;
            assert!(
                !bare_name_bound_only_by_std_globs(&index, owner, test),
                "{name}: another route may bind the bare name"
            );
        }
        Ok(())
    }

    /// A raw-identifier definition in the test's own module binds the bare
    /// name ahead of any glob, so the standard-glob rule stays out.
    #[test]
    fn a_raw_definition_beside_a_std_glob_is_still_the_owner() -> Result<(), String> {
        let index = index(&[(
            "src/lib.rs",
            "\
use std::cmp::*;

pub fn r#max(a: u32, b: u32) -> u32 {
    if a > b { a } else { b }
}

#[test]
fn raw_definition_case() {
    assert_eq!(r#max(3, 3), 3);
}
",
        )]);
        let owner = index
            .functions()
            .iter()
            .find(|function| function.name.trim_start_matches("r#") == "max")
            .ok_or("owner `r#max` must be indexed")?;
        let test = index
            .tests()
            .iter()
            .find(|test| test.name == "raw_definition_case")
            .ok_or("test `raw_definition_case` must be indexed")?;
        assert!(!bare_name_bound_only_by_std_globs(&index, owner, test));
        assert!(!test_calls_only_a_renamed_other_function(
            &index, owner, test
        ));
        Ok(())
    }

    /// #14069 through the related-test relation `ripr check` uses.
    #[test]
    fn a_std_glob_bound_call_relates_by_name_only() -> Result<(), String> {
        use crate::domain::{
            DeltaKind, Probe, ProbeFamily, ProbeId, RelationReason, SourceLocation,
        };
        let index = std_glob_index();
        let (owner, _) = std_glob_parts(&index, "std_glob_only_case")?;
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:test".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 1),
            owner: Some(owner.id.clone()),
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: None,
            after: Some("a > b".to_string()),
            expression: "a > b".to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        };
        let related = super::super::related_tests::find_related_tests(
            &probe,
            Some(owner),
            &index,
            true,
            None,
            None,
        );
        let reason_of = |name: &str| {
            related
                .iter()
                .find(|(test, _)| test.name == name)
                .map(|(_, reason)| *reason)
        };
        for name in STD_GLOB_CASES {
            assert_ne!(
                reason_of(name),
                Some(RelationReason::DirectOwnerCall),
                "{name}: the test calls the standard `max`, never the owner"
            );
        }
        for name in STD_GLOB_KEPT_CASES {
            assert_eq!(
                reason_of(name),
                Some(RelationReason::DirectOwnerCall),
                "{name}: the owner call keeps its direct relation"
            );
        }
        Ok(())
    }

    /// The #14087 single-file crate: a unique-name owner at the root beside a
    /// differently named function, and one test module with `items` and a
    /// test named `bound` whose body is `body`.
    fn value_item_lib(items: &str, body: &str) -> String {
        format!(
            "pub fn render(x: i32) -> i32 {{\n    x + 1\n}}\n\
             pub fn other(x: i32) -> i32 {{\n    x * 2\n}}\n\
             #[cfg(test)]\nmod tests {{\n{items}\n    #[test]\n    fn bound() {{\n        {body}\n    }}\n}}\n"
        )
    }

    /// Whether the `bound` test of `source` is withheld from the root
    /// `render` by [`test_calls_only_a_local_value_item`], and whether a bare
    /// `render(..)` in it may still lend a boundary input.
    fn value_item_reading(source: &str) -> Option<(bool, bool)> {
        let index = index(&[("src/lib.rs", source)]);
        let owner = index
            .functions()
            .iter()
            .find(|function| function.id.0.ends_with("lib.rs::render"));
        let test = index.tests().iter().find(|test| test.name == "bound");
        assert!(
            owner.is_some() && test.is_some(),
            "the root `render` and the `bound` test must be indexed: {source}"
        );
        let (owner, test) = (owner?, test?);
        Some((
            test_calls_only_a_local_value_item(&index, owner, test),
            qualified_owner_calls_resolve(&index, owner, test, "render(2)", test.start_line + 1),
        ))
    }

    /// #14087: a `const`, `static` or tuple `struct` of the owner's name in a
    /// scope around the test binds the bare call to itself. It beats a glob
    /// and every enclosing scope, so the owner never runs: the test is
    /// withheld and its call lends no boundary input.
    #[test]
    fn a_bare_call_bound_by_a_local_value_item_never_names_the_owner() {
        const BARE: &str = "assert_eq!(render(2), 4);";
        let cases = [
            (
                "module const",
                "    const render: fn(i32) -> i32 = super::other;",
                BARE.to_string(),
            ),
            (
                "module static",
                "    static render: fn(i32) -> i32 = super::other;",
                BARE.to_string(),
            ),
            (
                "module const beside a glob of the owner's module",
                "    use super::*;\n    const render: fn(i32) -> i32 = other;",
                BARE.to_string(),
            ),
            (
                "tuple struct constructor",
                "    #[derive(Debug, PartialEq)]\n    struct render(i32);",
                "assert_eq!(render(2), render(2));".to_string(),
            ),
            (
                "const at the top of the test body",
                "    use super::*;",
                format!("const render: fn(i32) -> i32 = other; {BARE}"),
            ),
        ];
        for (label, items, body) in cases {
            let source = value_item_lib(items, &body);
            assert_eq!(
                value_item_reading(&source),
                Some((true, false)),
                "{label}: {source}"
            );
        }
    }

    /// The controls for the rule above: each keeps the prior reading, so the
    /// withholding is the value item's and nothing else's.
    #[test]
    fn a_local_value_item_withholds_only_the_bare_calls_it_binds() {
        const BARE: &str = "assert_eq!(render(2), 3);";
        let cases = [
            (
                "no item: the glob supplies the owner",
                "    use super::*;",
                BARE.to_string(),
            ),
            (
                "a braced struct binds no value",
                "    use super::*;\n    struct render { x: i32 }",
                BARE.to_string(),
            ),
            (
                "a unit struct is not callable",
                "    use super::*;\n    struct render;",
                BARE.to_string(),
            ),
            (
                "a differently named const",
                "    use super::*;\n    const rendered: fn(i32) -> i32 = other;",
                BARE.to_string(),
            ),
            (
                "a const inside a nested block binds only there",
                "    use super::*;",
                format!("{{ const render: fn(i32) -> i32 = other; let _ = render; }} {BARE}"),
            ),
        ];
        for (label, items, body) in cases {
            let source = value_item_lib(items, &body);
            let reading = value_item_reading(&source);
            assert_eq!(
                reading.map(|(withheld, _)| withheld),
                Some(false),
                "{label}: {source}"
            );
        }
        // The first three still lend the bare call as an owner input.
        for (items, body) in [
            ("    use super::*;", BARE),
            ("    use super::*;\n    struct render { x: i32 }", BARE),
            (
                "    use super::*;\n    const rendered: fn(i32) -> i32 = other;",
                BARE,
            ),
        ] {
            let source = value_item_lib(items, body);
            assert_eq!(value_item_reading(&source), Some((false, true)), "{source}");
        }
        // A qualified call of the owner beside the item names the owner: the
        // test keeps its relation although the bare name is bound away.
        let qualified = value_item_lib(
            "    const render: fn(i32) -> i32 = super::other;",
            "assert_eq!(super::render(2), 3); assert_eq!(render(2), 4);",
        );
        assert_eq!(
            value_item_reading(&qualified),
            Some((false, false)),
            "{qualified}"
        );
        // The owner passed as a value may still run.
        let as_value = value_item_lib(
            "    const render: fn(i32) -> i32 = super::other;",
            "let f: fn(i32) -> i32 = super::render; assert_eq!(f(2), 3); assert_eq!(render(2), 4);",
        );
        assert_eq!(
            value_item_reading(&as_value).map(|(withheld, _)| withheld),
            Some(false),
            "{as_value}"
        );
        // A const in a sibling module is not in scope.
        let sibling = "pub fn render(x: i32) -> i32 {\n    x + 1\n}\n\
             pub fn other(x: i32) -> i32 {\n    x * 2\n}\n\
             #[cfg(test)]\nmod elsewhere {\n    const render: fn(i32) -> i32 = super::other;\n}\n\
             #[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn bound() {\n        assert_eq!(render(2), 3);\n    }\n}\n";
        assert_eq!(
            value_item_reading(sibling),
            Some((false, true)),
            "{sibling}"
        );
        // A `cfg` alternative of the owner in the owner's own module keeps
        // both readings: the call is unsettled, not settled away.
        let alternative = "#[cfg(not(test))]\npub fn render(x: i32) -> i32 {\n    x + 1\n}\n\
             #[cfg(test)]\nconst render: fn(i32) -> i32 = other;\n\
             pub fn other(x: i32) -> i32 {\n    x * 2\n}\n\
             #[test]\nfn bound() {\n    assert_eq!(render(2), 4);\n}\n";
        assert_eq!(
            value_item_reading(alternative).map(|(withheld, _)| withheld),
            Some(false),
            "{alternative}"
        );
    }

    /// #14087 among same-named rivals: the item beats the glob of the
    /// owner's module, so the call settles away instead of on the owner.
    #[test]
    fn a_local_value_item_beats_a_glob_of_the_owners_module() {
        let source = format!(
            "{RENDER_LIB}\n#[cfg(test)]\nmod tests {{\n    use crate::a::*;\n    \
             const render: fn(i32) -> i32 = crate::b::render;\n    \
             #[test]\n    fn through_the_const() {{ assert_eq!(render(2), 4); }}\n}}\n\
             #[cfg(test)]\nmod control {{\n    use crate::a::*;\n    \
             #[test]\n    fn through_the_glob() {{ assert_eq!(render(2), 3); }}\n}}\n"
        );
        let index = index(&[("src/lib.rs", source.as_str())]);
        assert_eq!(
            settle(&index, "::a::render", "through_the_const"),
            Some(CallTarget::Other)
        );
        assert_eq!(
            settle(&index, "::a::render", "through_the_glob"),
            Some(CallTarget::Owner)
        );
    }

    /// #14087 on the retained selection path: diff-mode related tests drop
    /// the test whose only call is bound by the item, and keep the one that
    /// reaches the owner through the glob.
    #[test]
    fn related_tests_drop_a_test_whose_bare_call_a_local_value_item_binds() {
        use crate::domain::{
            DeltaKind, Probe, ProbeFamily, ProbeId, RelationReason, SourceLocation, SymbolId,
        };
        let source = "pub fn render(x: i32) -> i32 {\n    x + 1\n}\n\
             pub fn other(x: i32) -> i32 {\n    x * 2\n}\n\
             #[cfg(test)]\nmod hidden {\n    const render: fn(i32) -> i32 = super::other;\n    \
             #[test]\n    fn through_the_const() {\n        assert_eq!(render(2), 4);\n    }\n}\n\
             #[cfg(test)]\nmod tests {\n    use super::*;\n    \
             #[test]\n    fn through_the_glob() {\n        assert_eq!(render(2), 3);\n    }\n}\n";
        let index = index(&[("src/lib.rs", source)]);
        let owner = index
            .functions()
            .iter()
            .find(|function| function.id.0.ends_with("lib.rs::render"));
        assert!(owner.is_some(), "the root `render` must be indexed");
        let Some(owner) = owner else {
            return;
        };
        let probe = Probe {
            before_condition: None,
            id: ProbeId("probe:render".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 1),
            owner: Some(SymbolId(owner.id.0.clone())),
            family: ProbeFamily::ReturnValue,
            delta: DeltaKind::Value,
            before: None,
            after: Some("x + 1".to_string()),
            expression: "x + 1".to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        };
        let related: Vec<(String, RelationReason)> =
            super::super::related_tests::find_related_tests(
                &probe,
                Some(owner),
                &index,
                true,
                None,
                None,
            )
            .into_iter()
            .map(|(test, reason)| (test.name.clone(), reason))
            .collect();
        assert_eq!(
            related,
            vec![(
                "through_the_glob".to_string(),
                RelationReason::DirectOwnerCall
            )],
            "{source}"
        );
    }

    /// #14087 shape B: a `use` leaf spelled as a raw identifier binds the
    /// plain name. Read as `r#render` it bound nothing a bare `render(..)`
    /// could find, so a glob of the other module supplied the name instead.
    #[test]
    fn a_raw_identifier_import_leaf_binds_the_plain_name() {
        let source = "\
pub mod a {
    pub fn render(x: i32) -> i32 {
        x + 1
    }
}

pub mod b {
    pub fn render(x: i32) -> i32 {
        x * 2
    }
}

#[cfg(test)]
mod raw_beats_glob {
    use crate::a::*;
    use crate::b::r#render;

    #[test]
    fn raw_leaf_of_b_beside_a_glob_of_a() {
        assert_eq!(render(2), 4);
    }
}

#[cfg(test)]
mod raw_alone {
    use crate::a::r#render;

    #[test]
    fn raw_leaf_of_a() {
        assert_eq!(render(1), 2);
    }
}

#[cfg(test)]
mod raw_group {
    use crate::{r#b::{r#render}};

    #[test]
    fn raw_segments_in_a_group() {
        assert_eq!(render(2), 4);
    }
}

#[cfg(test)]
mod raw_rename {
    use crate::b::render as r#render;

    #[test]
    fn raw_rename_to_the_same_name() {
        assert_eq!(render(2), 4);
    }
}

pub mod r#c {
    pub fn render(x: i32) -> i32 {
        x * 3
    }

    #[cfg(test)]
    mod inside_raw_module {
        use super::*;

        #[test]
        fn glob_of_the_raw_declared_parent() {
            assert_eq!(render(2), 6);
        }
    }
}

#[cfg(test)]
mod raw_declared_module {
    use crate::r#c::render;

    #[test]
    fn raw_path_to_a_raw_declared_module() {
        assert_eq!(render(2), 6);
    }
}

#[cfg(test)]
mod plain_path_to_raw_module {
    use crate::c::render;

    #[test]
    fn plain_path_to_a_raw_declared_module() {
        assert_eq!(render(2), 6);
    }
}
";
        let index = index(&[("src/lib.rs", source)]);
        let a = "lib.rs::a::render";
        let b = "lib.rs::b::render";
        // A module declared `mod r#c` is the module `c`: an import path
        // spelled either way, and a glob of it from inside, reach its
        // `render` and no other.
        for test in [
            "raw_path_to_a_raw_declared_module",
            "plain_path_to_a_raw_declared_module",
            "glob_of_the_raw_declared_parent",
        ] {
            assert_eq!(
                settle(&index, "::r#c::render", test),
                Some(CallTarget::Owner),
                "{test} against c"
            );
            assert_eq!(
                settle(&index, a, test),
                Some(CallTarget::Other),
                "{test} against a"
            );
        }
        for (test, on_a, on_b) in [
            (
                "raw_leaf_of_b_beside_a_glob_of_a",
                CallTarget::Other,
                CallTarget::Owner,
            ),
            ("raw_leaf_of_a", CallTarget::Owner, CallTarget::Other),
            (
                "raw_segments_in_a_group",
                CallTarget::Other,
                CallTarget::Owner,
            ),
            (
                "raw_rename_to_the_same_name",
                CallTarget::Other,
                CallTarget::Owner,
            ),
        ] {
            assert_eq!(settle(&index, a, test), Some(on_a), "{test} against a");
            assert_eq!(settle(&index, b, test), Some(on_b), "{test} against b");
        }
    }

    /// #12857: an attribute macro on a generated test can rewrite its body,
    /// including adding a rebinding `use`, so the test must not borrow the
    /// invocation-site scopes. Known harness and body-preserving attributes
    /// keep the credit.
    #[test]
    fn attribute_macro_on_a_generated_test_takes_no_invocation_scopes()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = std::env::temp_dir().join(format!(
            "ripr-macro-attr-identity-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        std::fs::create_dir_all(root.join("src"))?;
        std::fs::create_dir_all(root.join("tests"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"modules\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )?;
        std::fs::write(root.join("src/lib.rs"), "pub mod a;\npub mod b;\n")?;
        std::fs::write(
            root.join("src/a.rs"),
            "pub fn render(x: i32) -> i32 {\n    x + 1\n}\n",
        )?;
        std::fs::write(
            root.join("src/b.rs"),
            "pub fn render(x: i32) -> i32 {\n    x + 2\n}\n",
        )?;
        std::fs::write(
            root.join("tests/gen.rs"),
            "macro_rules! harness {\n    ($name:ident) => {\n        #[test]\n        #[ignore]\n        #[allow(unused)]\n        #[doc = \"Checks an opening ( token\"]\n        #[must_use = \"x\"]\n        #[doc = \"x\"]\n        #[deprecated = \"x\"]\n        fn $name() {\n            assert_eq!(render(1), 2);\n        }\n    };\n}\n\nmacro_rules! injected {\n    ($name:ident) => {\n        #[test]\n        #[helpers::inject]\n        fn $name() {\n            assert_eq!(render(1), 2);\n        }\n    };\n}\n\nmod cases {\n    use modules::a::render;\n    harness!(harness_case);\n    injected!(injected_case);\n}\n",
        )?;
        let index = crate::analysis::facts::build_index(
            &root,
            &[
                PathBuf::from("src/lib.rs"),
                PathBuf::from("src/a.rs"),
                PathBuf::from("src/b.rs"),
                PathBuf::from("tests/gen.rs"),
            ],
        );
        let _ = std::fs::remove_dir_all(&root);
        let index = index?;
        // Positive control: `#[ignore]`, `#[allow]` and `#[doc]` do not rewrite
        // a body, even when a doc string holds an unmatched `(`.
        assert_eq!(
            settle(&index, "/a.rs::render", "harness_case"),
            Some(CallTarget::Owner)
        );
        // The unknown attribute macro must be indexed, or the negative below
        // is vacuous.
        assert!(
            index
                .tests()
                .iter()
                .any(|test| test.name == "injected_case"),
            "the attribute-macro case must be indexed"
        );
        assert_ne!(
            settle(&index, "/a.rs::render", "injected_case"),
            Some(CallTarget::Owner)
        );
        Ok(())
    }
}
