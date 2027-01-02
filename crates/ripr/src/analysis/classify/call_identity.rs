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
use crate::analysis::executable_tests::without_duplicate_suffix;
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::extract::stringify_ranges;
use crate::analysis::facts::{FunctionContainer, FunctionImplContext};
use crate::analysis::syntax::{
    NameScope, NameScopes, RustModuleTreeEdge, UseBinding, rust_module_tree_scan, unraw_identifier,
};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// What the root items of a test's home file bind an owner's bare name to
/// (#14466), before any one test's own scope is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::analysis) enum TestFileRootBinding {
    /// A root `fn`, `const`, `static` or macro call rebinds the name.
    Rebound,
    /// No root item or explicit root import binds the name.
    Unbound,
    /// An explicit root import binds the name. `rival_when_unsettled` is the
    /// textual reading used when the call identity does not settle it.
    Imported { rival_when_unsettled: bool },
}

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

/// Macro-rebound answers by module-edge reading and requested name set.
type MacroReboundMemo = crate::analysis::sync_memo::SyncMemo<
    BTreeMap<(bool, Vec<String>), Arc<std::sync::OnceLock<Arc<super::activation::ReboundSites>>>>,
>;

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

/// Memo key for the sibling-forward answer: the owner's id and the path of the
/// module that holds the other type (#19948).
type SiblingForwardKey = (String, Vec<String>);

mod dependency_name;
mod free_fn_files;
mod loaded_test_file;
mod local_macro_items;
mod moved_modules;
mod rename_spellings;
mod sibling_forward;
mod spelled_inherent_owner;
mod test_file_type;
pub(super) use dependency_name::test_calls_the_dependencys_item;
pub(in crate::analysis) use dependency_name::test_calls_the_owner_in_its_dependency;
pub(in crate::analysis) use loaded_test_file::loaded_test_helper_call_resolves;
pub(super) use local_macro_items::local_macros_cannot_rebind_path_root;
pub(in crate::analysis) use test_file_type::qualified_calls_bind_test_file_type;
pub(in crate::analysis::classify) use test_file_type::{
    test_names_type_beside, type_declared_beside,
};

/// File, first line, last line, name and call kind of a function whose
/// unindexed rivals are asked for.
pub(super) type UnindexedRivalKey = (
    std::path::PathBuf,
    usize,
    usize,
    String,
    super::owner_pin::CallKind,
);

/// Test file, first line and name of a test, the imported name and what is
/// asked about it.
type TestModuleImportKey = (std::path::PathBuf, usize, String, String, TestModuleImport);

/// The index's storage identity, the slots of an owner and a test in it,
/// whether a formatting dispatch already bound the call, and whether the index
/// spans the workspace.
pub(super) type OwnerRelationKey = ((usize, usize, u64), usize, usize, bool, bool);

/// A question about the `use` items of the modules around a test.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum TestModuleImport {
    /// Whether one may rebind a free function of the name.
    RebindsFreeFunction,
    /// Whether one names the file root's tuple struct of the name.
    ParentTupleStruct,
}

/// `(bare name, enum name, test file)`.
type EnumVariantValueKey = (String, String, std::path::PathBuf, String);

/// Per-index memos for the call-identity family (#7716 residual).
///
/// Owner span (file, start line, end line) to each body text seen on that
/// span and whether it uses a rebound integer type name.
pub(super) type ReboundIntegerUseByOwner =
    BTreeMap<(PathBuf, usize, usize), Vec<(crate::analysis::rust_index::SourceText, bool)>>;

/// #21901: the macro names the workspace defines, read once per
/// index. See `owner_pin::single_exit_unwrap::macro_made_name`.
#[derive(Debug, Default)]
pub(super) struct MacroDefinitions {
    /// Every name a `macro_rules!` defines.
    pub(super) defined: BTreeSet<String>,
    /// Some macro may define macros `defined` does not list.
    pub(super) defines_macros: bool,
    /// Some file holds `#[macro_use] extern crate`, other than of the
    /// standard crates.
    pub(super) macro_use_crate: bool,
}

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
    /// #20056: the modules and constant-making macros the workspace names.
    pub(super) workspace_names: super::arm_selection::WorkspaceNameMemos,
    /// #19968: per owner name, the positions in `index.tests()` of the
    /// asserting, not ignored tests whose raw body spells that name. The
    /// answer reads the index alone, so every finding on one owner shares one
    /// pass over the workspace's tests.
    pub(super) asserting_tests_spelling:
        crate::analysis::sync_memo::SyncMemo<BTreeMap<String, Arc<Vec<usize>>>>,
    /// #21429: what [`test_file_answer`] read from a test file, per (file,
    /// question).
    test_file_answers: crate::analysis::sync_memo::SyncMemo<BTreeMap<(PathBuf, String), bool>>,
    /// #22116: per owner id, the positions in `index.tests()` of the first tests
    /// that may run the owner on a value a function returned to them.
    pub(super) returned_value_tests:
        crate::analysis::sync_memo::SyncMemo<BTreeMap<String, Arc<Vec<usize>>>>,
    /// One workspace shape pass per index, shared by every
    /// [`OwnerCallIdentity`] construction and the `#[path]` remap check.
    shapes: std::sync::OnceLock<BTreeMap<Option<String>, std::sync::Arc<PackageCallIdentityShape>>>,
    /// One identity per owner definition per run. Its per-test memo and
    /// scope parses then serve every probe and every pin of the run instead
    /// of dying with each construction.
    identities: Mutex<SharedIdentities>,
    /// #19134: whether any indexed file rebinds a prelude derive name (or a
    /// `std`/`core`/`alloc` root), and whether any holds a glob import rooted
    /// outside those roots and the workspace; then the names that
    /// `workspace_glob_roots` gives. One workspace pass per index.
    entry_prelude_macro_shape: std::sync::OnceLock<(bool, bool, BTreeSet<String>)>,
    /// #23184: per library root file, the audited macro names a
    /// `#[macro_use] extern crate` may take from it.
    pub(super) macro_use_names:
        crate::analysis::sync_memo::SyncMemo<BTreeMap<PathBuf, Option<Arc<BTreeSet<String>>>>>,
    /// #22068: what the reading of untouched parts asks of the workspace.
    pub(super) part_read_workspace:
        std::sync::OnceLock<super::untouched_part_read::PartReadWorkspace>,
    /// #19134: each indexed file's crate roots by the execution-context
    /// authority (`None` when its module ancestry is unresolved).
    crate_roots_by_file: std::sync::OnceLock<BTreeMap<PathBuf, Option<BTreeSet<PathBuf>>>>,
    /// #14466: what a test file's root items bind an owner's name to, per
    /// (test file, owner). The value checks ask once per (seam, related test,
    /// assertion), and each ask read and walked the whole test file.
    pub(in crate::analysis) test_file_root_bindings:
        crate::analysis::sync_memo::SyncMemo<BTreeMap<(PathBuf, String), TestFileRootBinding>>,
    /// #20645: where production code constructs each enum variant asked about,
    /// by variant name. Only a guard whose error a test pins exactly asks.
    pub(in crate::analysis) error_variant_sites: crate::analysis::sync_memo::SyncMemo<
        BTreeMap<String, std::sync::Arc<crate::analysis::test_grip_evidence::VariantSites>>,
    >,
    /// #20645: whether anything a function may call leads back to it, by
    /// function id. Asked only for the guard of an exactly pinned error.
    pub(in crate::analysis) owner_reentry:
        crate::analysis::sync_memo::SyncMemo<BTreeMap<String, std::sync::Arc<bool>>>,
    pub(super) bound_integer_names_by_file:
        crate::analysis::sync_memo::SyncMemo<BTreeMap<PathBuf, Vec<&'static str>>>,
    /// #13577: [`super::owner_uses_rebound_integer_name`] per owner, keyed by
    /// file and line span and checked against the owner's body text. The
    /// value checks ask once per (seam, related test, assertion), and each
    /// ask masked and searched the whole owner body.
    pub(super) rebound_integer_use_by_owner:
        crate::analysis::sync_memo::SyncMemo<ReboundIntegerUseByOwner>,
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
    /// #6900: every binding site in the workspace that may rebind a trusted
    /// non-returning macro name, for the owner-side return-path gate. Parsed
    /// once per index; files whose stored candidates rule every name out
    /// are skipped.
    pub(super) owner_macro_binding_sites:
        std::sync::OnceLock<Vec<super::owner_pin::OwnerMacroBindingSite>>,
    /// #9218: the same per owner, built even when the owner has no
    /// same-named rival, for resolving a qualified call's spelled path.
    solo_identities: Mutex<SoloIdentities>,
    /// #19001: the flat-bin placement of each `src/bin/<name>.rs` asked
    /// about, so the manifest reads behind it run once per file per index
    /// rather than once per layout or module-path query.
    mounted_flat_bins: crate::analysis::sync_memo::SyncMemo<
        BTreeMap<PathBuf, std::sync::Arc<Option<MountedFlatBin>>>,
    >,
    /// RIPR-SPEC-0035: every workspace `const`/`static` by name with its
    /// file and masked initializer, built once per index on first use by
    /// the owner-return pin's self-computed expected-value check.
    constants: std::sync::OnceLock<ConstantTable>,
    /// #19210: whether a built `tests/` target loads each test file asked
    /// about, so the chain walk and manifest reads run once per file.
    loaded_test_files:
        crate::analysis::sync_memo::SyncMemo<BTreeMap<PathBuf, std::sync::Arc<bool>>>,
    /// #19210: whether each package's composition is fully modeled, one
    /// whole-index pass per package rather than per queried test file.
    settled_packages:
        crate::analysis::sync_memo::SyncMemo<BTreeMap<Option<String>, std::sync::Arc<bool>>>,
    /// #19634: whether each owner file's module-declaration chain from its
    /// library root is unique and ungated, read once per file per index.
    owner_module_chains:
        crate::analysis::sync_memo::SyncMemo<BTreeMap<PathBuf, std::sync::Arc<bool>>>,
    /// #19948: whether a same-named type's method in another module only
    /// forwards to the owner, keyed by (owner id, that module's path).
    sibling_forwards:
        crate::analysis::sync_memo::SyncMemo<BTreeMap<SiblingForwardKey, std::sync::Arc<bool>>>,
    /// #19634: whether a non-integration-test file of the owner's or the
    /// test's package may rebind an inert std macro name, keyed by (owner
    /// package, test package, alias crate name) and so shared by every test
    /// of those packages instead of rescanning the packages per (owner, test).
    inert_macro_rebinding: crate::analysis::sync_memo::SyncMemo<
        BTreeMap<InertMacroRebindingKey, std::sync::Arc<bool>>,
    >,
    /// #9209: the workspace's non-plain `Drop` impls, read once per index so
    /// `drop_is_plain` is a lookup instead of a per-probe corpus parse.
    drop_impls: std::sync::OnceLock<super::element_field_pin::DropImplIndex>,
    /// The whole-index tables behind the tested-production-caller walk,
    /// read once per index instead of once per probe.
    production_caller_links: std::sync::OnceLock<super::reach::ProductionCallerLinks>,
    /// #9638: how many `struct`/`enum`/`union`/`type` items of each name the
    /// workspace declares, read once per index so a receiver-type check is a
    /// lookup instead of a masked scan of every indexed file.
    type_name_counts: std::sync::OnceLock<BTreeMap<String, usize>>,
    /// #5334: every name some `type NAME` item (alias or associated type)
    /// declares, read once per index for the sole-std-`FromStr` reading.
    type_alias_names: std::sync::OnceLock<std::collections::BTreeSet<String>>,
    /// #21901: see [`MacroDefinitions`].
    macro_definitions: std::sync::OnceLock<MacroDefinitions>,
    /// #11613: see [`super::owner_pin::names_after_type_or_as`].
    pub(super) names_after_type_or_as: std::sync::OnceLock<std::collections::BTreeSet<String>>,
    /// Per-key boolean answers that are pure functions of the index sources
    /// (#5334: the sole std `from_str` impl of an owner, the typed uniqueness
    /// of an associated callee, a module name's declaration ambiguity), so a
    /// chain climb or a per-test route asks once per key instead of rescanning
    /// every function or file.
    memo_flags: crate::analysis::sync_memo::SyncMemo<BTreeMap<String, std::sync::Arc<bool>>>,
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
    /// #10977: whole-index macro-rebound answers keyed by whether `#[macro_use]`
    /// modules resolve to their indexed files (#17911) and the requested name set, so the fixed-set production callers share one parser-backed
    /// scan per set instead of rescanning the corpus per probe.
    macro_rebound: MacroReboundMemo,
    /// #16197: every indexed `<package>/src` directory, for the reach of a
    /// macro-expanded binding site.
    pub(super) src_dirs: std::sync::OnceLock<BTreeSet<std::path::PathBuf>>,
    /// #16197: per file, whether an ordinary module path from a library root
    /// `cargo test` runs compiles it.
    pub(super) ordinarily_tested:
        crate::analysis::sync_memo::SyncMemo<BTreeMap<std::path::PathBuf, bool>>,
    /// #22234: how many parse-assertion prep tables were built on this index.
    /// Test-only scaling probe: every assertion of one related test must reuse
    /// the first prep instead of re-parsing its body.
    #[cfg(test)]
    parse_assertion_prep_builds: std::sync::atomic::AtomicUsize,
    /// #22234: per (owner, test, impl type), linked parse sites and scope
    /// syntax for parse-result assertion admission (#5334).
    parse_assertion_preps: crate::analysis::sync_memo::SyncMemo<
        BTreeMap<String, std::sync::Arc<super::related_tests::ParseAssertionPrep>>,
    >,
    /// #22234: per `from_str` owner id, the `type Err = ..` name when declared.
    parse_owner_error_types:
        crate::analysis::sync_memo::SyncMemo<BTreeMap<String, std::sync::Arc<Option<String>>>>,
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
    /// #8629: which files define a free function of a name, so a pair whose
    /// test file defines no rival never builds a [`LocalRivalKey`].
    free_fn_files: free_fn_files::FreeFnFiles,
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
    /// Yes/no facts that depend on the indexed sources alone, each under a
    /// key that starts with its own prefix and names everything else the
    /// answer depends on: workspace `use`/`extern crate` bindings (does any
    /// file bind a name, rebind a std root), and per-file answers such as
    /// whether a test file declares a free function of a name. Each answer
    /// reads the whole index or many files, so it is read once per index.
    workspace_import_facts: Mutex<BTreeMap<String, bool>>,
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
    /// #8629: whether some file holds a competing `fn name` the parser never
    /// indexed, per (file, first line, last line, name, call kind) of the
    /// function asked about. Each answer reads every indexed source and
    /// depends on the index alone.
    unindexed_rivals: Mutex<BTreeMap<UnindexedRivalKey, bool>>,
    /// #8629: what the modules around a test import, per (test file, first
    /// line, test name, imported name, question). Each answer walks the whole
    /// test file to find the test, and is asked per receiver.
    test_module_imports: Mutex<BTreeMap<TestModuleImportKey, bool>>,
    /// #8629: how a test that names an owner relates to it, read once per
    /// (owner, test) instead of once per changed expression of the owner.
    owner_relations: Mutex<BTreeMap<OwnerRelationKey, crate::domain::RelationReason>>,
    /// #8629 test witness: how many of the answers above were computed.
    #[cfg(test)]
    pub(super) repeated_scan_reads: std::sync::atomic::AtomicUsize,
    /// #12886: the cross-file resolver for assertion-forwarding workspace
    /// macros, built on first use by a gap that needs it.
    assertion_wrapper_visibility:
        std::sync::OnceLock<crate::analysis::facts::macro_visibility::MacroVisibility>,
    /// #21279: the cross-file resolver for every workspace macro, and per
    /// test file the macros whose expansion hides no call. Many probes ask
    /// about the same file.
    every_macro_visibility:
        std::sync::OnceLock<crate::analysis::facts::macro_visibility::MacroVisibility>,
    closed_macros: Mutex<BTreeMap<PathBuf, Arc<std::collections::BTreeSet<String>>>>,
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
    /// #8664: the use-statement and macro-site scans behind
    /// `ProbeContext::test_file_imports_foreign_callee_name` for contexts the
    /// classifier did not attach a run-scoped scan to (the repo-seam arm
    /// readings). Without it each such question re-parsed the test file.
    pub(super) file_use_statements: super::FileUseStatements,
    /// #19619: per test file, the facts the test-file-type reading reads
    /// once instead of once per (test, owner) pair.
    test_file_facts: Mutex<BTreeMap<PathBuf, Arc<test_file_type::FileFacts>>>,
    /// #19619: which indexed files may compile another file's text (`mod`,
    /// `#[path]`, `include!`), read once per index.
    test_file_mounts: std::sync::OnceLock<test_file_type::Mounts>,
    /// #19954: what a spelled call of an owner needs to know of that owner,
    /// by owner id.
    spelled_owner_readings: crate::analysis::sync_memo::SyncMemo<
        BTreeMap<String, std::sync::Arc<spelled_inherent_owner::OwnerReading>>,
    >,
    /// #19954: each test file's path roots and functions, parsed once however
    /// many of its tests spell a call.
    spelled_caller_files: crate::analysis::sync_memo::SyncMemo<
        BTreeMap<PathBuf, std::sync::Arc<spelled_inherent_owner::TestFileReading>>,
    >,
    /// #19954 review: the same chain answer for a same-crate caller, keyed by
    /// the caller's build (`true` for a unit-test build) because a `cfg`
    /// established for that build does not gate the chain for it.
    owner_module_chains_for_build:
        crate::analysis::sync_memo::SyncMemo<BTreeMap<(PathBuf, bool), std::sync::Arc<bool>>>,
}

impl CallIdentityMemos {
    /// The memoized test-file facts of `file`, built by `build` on first use
    /// (rebuilt, not cached, if the lock is poisoned).
    fn test_file_facts(
        &self,
        file: &std::path::Path,
        build: impl FnOnce() -> test_file_type::FileFacts,
    ) -> Arc<test_file_type::FileFacts> {
        if let Ok(cache) = self.test_file_facts.lock()
            && let Some(found) = cache.get(file)
        {
            return Arc::clone(found);
        }
        let built = Arc::new(build());
        if let Ok(mut cache) = self.test_file_facts.lock() {
            cache.insert(file.to_path_buf(), Arc::clone(&built));
        }
        built
    }

    /// The workspace's module mounts, built by `build` on first use.
    fn test_file_mounts(
        &self,
        build: impl FnOnce() -> test_file_type::Mounts,
    ) -> &test_file_type::Mounts {
        self.test_file_mounts.get_or_init(build)
    }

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
    pub(in crate::analysis) fn function_positions_named<'m>(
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

    /// The memoized answer of [`Self::unindexed_rivals`] for `key`, computed by
    /// `compute` on first use (recomputed, not cached, if the lock is poisoned).
    pub(super) fn unindexed_rival(
        &self,
        key: UnindexedRivalKey,
        compute: impl FnOnce() -> bool,
    ) -> bool {
        self.scan_once(&self.unindexed_rivals, key, compute)
    }

    /// The memoized answer of [`Self::test_module_imports`] for `name` in the
    /// modules around `test`, computed by `compute` on first use (recomputed,
    /// not cached, if the lock is poisoned).
    pub(super) fn test_module_import(
        &self,
        test: &TestSummary,
        name: &str,
        question: TestModuleImport,
        compute: impl FnOnce() -> bool,
    ) -> bool {
        let key = (
            test.file.clone(),
            test.start_line,
            test.name.clone(),
            name.to_string(),
            question,
        );
        self.scan_once(&self.test_module_imports, key, compute)
    }

    /// The memoized answer of [`Self::owner_relations`] for `key`, computed by
    /// `compute` on first use (recomputed, not cached, if the lock is poisoned).
    pub(super) fn owner_relation(
        &self,
        key: OwnerRelationKey,
        compute: impl FnOnce() -> crate::domain::RelationReason,
    ) -> crate::domain::RelationReason {
        self.scan_once(&self.owner_relations, key, compute)
    }

    fn scan_once<K: Ord, V: Copy>(
        &self,
        memo: &Mutex<BTreeMap<K, V>>,
        key: K,
        compute: impl FnOnce() -> V,
    ) -> V {
        if let Ok(cache) = memo.lock()
            && let Some(found) = cache.get(&key)
        {
            return *found;
        }
        #[cfg(test)]
        self.repeated_scan_reads
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let answer = compute();
        if let Ok(mut cache) = memo.lock() {
            cache.insert(key, answer);
        }
        answer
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

    /// The memoized whole-index import fact `key`, computed by `compute` on
    /// first use (recomputed, not cached, if the lock is poisoned).
    pub(super) fn workspace_import_fact(&self, key: &str, compute: impl FnOnce() -> bool) -> bool {
        if let Ok(cache) = self.workspace_import_facts.lock()
            && let Some(found) = cache.get(key)
        {
            return *found;
        }
        let answer = compute();
        if let Ok(mut cache) = self.workspace_import_facts.lock() {
            cache.insert(key.to_string(), answer);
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

    /// The memoized answer for one `(name, enum, test file, test)` variant
    /// query (the answer depends on the test's own module scope), computed by `compute` on first use (recomputed, not cached, if the
    /// lock is poisoned).
    pub(super) fn enum_variant_value(
        &self,
        name: &str,
        enum_name: &str,
        test_file: &std::path::Path,
        test_key: &str,
        compute: impl FnOnce() -> bool,
    ) -> bool {
        let key = (
            name.to_string(),
            enum_name.to_string(),
            test_file.to_path_buf(),
            test_key.to_string(),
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

    /// The memoized set of macros that hide no call from `file`'s text, read
    /// by `read` through the resolver of every workspace macro.
    pub(super) fn closed_macros(
        &self,
        index: &RustIndex,
        file: &std::path::Path,
        read: impl FnOnce(
            &crate::analysis::facts::macro_visibility::MacroVisibility,
        ) -> std::collections::BTreeSet<String>,
    ) -> Arc<std::collections::BTreeSet<String>> {
        if let Ok(cache) = self.closed_macros.lock()
            && let Some(closed) = cache.get(file)
        {
            return closed.clone();
        }
        let visibility = self.every_macro_visibility.get_or_init(|| {
            crate::analysis::facts::macro_visibility::MacroVisibility::for_every_macro(
                index
                    .files()
                    .iter()
                    .map(|(path, file)| (path.clone(), file.source.clone())),
            )
            .with_declared_roots(index.declared_crate_roots.clone())
        });
        let closed = Arc::new(read(visibility));
        if let Ok(mut cache) = self.closed_macros.lock() {
            cache.insert(file.to_path_buf(), closed.clone());
        }
        closed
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

    /// The memoized `type NAME` declaration names, built by `build` on first use.
    pub(super) fn type_alias_names(
        &self,
        build: impl FnOnce() -> std::collections::BTreeSet<String>,
    ) -> &std::collections::BTreeSet<String> {
        self.type_alias_names.get_or_init(build)
    }

    /// The memoized answer for `key`, computed by `compute` outside the lock
    /// on first use.
    pub(in crate::analysis) fn memo_flag(
        &self,
        key: String,
        compute: impl FnOnce() -> bool,
    ) -> bool {
        *self.memo_flags.get_or_build(&key, compute)
    }

    /// The linked-parse prep for `key`, built by `build` on first use.
    pub(super) fn parse_assertion_prep(
        &self,
        key: String,
        build: impl FnOnce() -> super::related_tests::ParseAssertionPrep,
    ) -> std::sync::Arc<super::related_tests::ParseAssertionPrep> {
        if let Some(found) = self.parse_assertion_preps.borrow().get(&key) {
            return std::sync::Arc::clone(found);
        }
        let built = std::sync::Arc::new(build());
        #[cfg(test)]
        self.parse_assertion_prep_builds
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        std::sync::Arc::clone(
            self.parse_assertion_preps
                .borrow_mut()
                .entry(key)
                .or_insert(built),
        )
    }

    /// How many parse-assertion prep tables this index built (#22234 scaling
    /// probe).
    #[cfg(test)]
    pub(in crate::analysis) fn parse_assertion_prep_build_count(&self) -> usize {
        self.parse_assertion_prep_builds
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The memoized `type Err` name of a `from_str` owner (#22234).
    pub(super) fn parse_owner_error_type(
        &self,
        key: String,
        build: impl FnOnce() -> Option<String>,
    ) -> Option<String> {
        (*self.parse_owner_error_types.get_or_build(&key, build)).clone()
    }

    /// The memoized macro definitions of #21901, built by `build` on first use.
    pub(super) fn macro_definitions(
        &self,
        build: impl FnOnce() -> MacroDefinitions,
    ) -> &MacroDefinitions {
        self.macro_definitions.get_or_init(build)
    }

    /// The memoized type-name declaration counts, built by `build` on first use.
    pub(super) fn type_name_counts(
        &self,
        build: impl FnOnce() -> BTreeMap<String, usize>,
    ) -> &BTreeMap<String, usize> {
        self.type_name_counts.get_or_init(build)
    }

    /// The memoized rebound answer for requested macro set `key`
    /// (sorted), computed by `compute` outside the map lock on first use.
    /// The scan is a pure function of the index sources, which never
    /// change after the build except through producers that
    /// [`clear`](Self::clear) these memos. Workers that miss one key
    /// together wait for the first to finish its scan rather than each
    /// walking the corpus (#21592); other keys stay free. The scan runs in
    /// line and never asks for a rebound answer, so the wait cannot cycle.
    pub(in crate::analysis) fn macro_rebound(
        &self,
        key: (bool, Vec<String>),
        compute: impl FnOnce() -> super::activation::ReboundSites,
    ) -> Arc<super::activation::ReboundSites> {
        let known = self.macro_rebound.borrow().get(&key).cloned();
        let cell = match known {
            Some(cell) => cell,
            None => self
                .macro_rebound
                .borrow_mut()
                .entry(key)
                .or_default()
                .clone(),
        };
        cell.get_or_init(|| {
            #[cfg(test)]
            self.rebound_scans
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Arc::new(compute())
        })
        .clone()
    }

    /// How many rebound memo entries were filled on this index, by an
    /// in-line scan or by the priming pass (#10977 scaling probe). Every
    /// repeated probe of one analysis must reuse the first scan, so a
    /// repeated fixed-set query keeps this at one.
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
    /// The module segments of every file a `#[path]` of the package moves,
    /// when all of them settle ([`moved_modules`], #21838).
    moved: Option<BTreeMap<String, Vec<String>>>,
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

/// What [`scan_call_identity_shapes`] reads from one indexed file.
struct CallIdentityFileReading {
    package: Option<String>,
    includes_source: bool,
    mounts_outside_directory: bool,
    /// A `#[path]` remap that may move a module: `Some(true)` when it only
    /// rearranges an integration-test crate.
    remap: Option<bool>,
    /// The moves behind a remap outside `tests/`, when each is readable.
    moves: Option<Vec<moved_modules::ModuleMove>>,
    root: Option<(CrateRootSource, std::sync::Arc<str>)>,
}

enum CrateRootSource {
    Lib,
    Main,
}

fn read_call_identity_file(
    index: &RustIndex,
    path: &Path,
    facts: crate::analysis::facts::FileFactsView<'_>,
) -> CallIdentityFileReading {
    let source = &facts.data().source;
    let remap = (has_path_attribute(source)
        && !path_attributes_only_select_cfg_alternatives(source))
    // A `tests/` file whose remaps stay in its own directory can only
    // rearrange that integration-test crate (#12771).
    .then(|| under_tests_dir(path) && path_attributes_stay_in_test_dir(source));
    let moves = (remap == Some(false))
        .then(|| moved_modules::module_moves(path, source))
        .flatten();
    let root = if under_tests_dir(path) {
        None
    } else {
        match src_body(&super::related_tests::normalize_path(path)) {
            Some("lib.rs") => Some((CrateRootSource::Lib, std::sync::Arc::clone(source))),
            Some("main.rs") => Some((CrateRootSource::Main, std::sync::Arc::clone(source))),
            _ => None,
        }
    };
    CallIdentityFileReading {
        package: package_key_in(index, path),
        includes_source: source_includes_a_file(source),
        mounts_outside_directory: has_path_attribute(source) && !path_literals_stay_below(source),
        remap,
        moves,
        root,
    }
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
    let mut moves: BTreeMap<Option<String>, Vec<_>> = BTreeMap::new();
    let mut includes: BTreeSet<Option<String>> = BTreeSet::new();
    let mut mounts: BTreeSet<Option<String>> = BTreeSet::new();
    let mut libs: BTreeMap<Option<String>, Vec<std::sync::Arc<str>>> = BTreeMap::new();
    let mut mains: BTreeMap<Option<String>, Vec<std::sync::Arc<str>>> = BTreeMap::new();
    // #18222: each file's reading is independent and some parse the file,
    // so they fan out where that is safe; the fold below stays in index order.
    let read_file = |(path, facts): (&PathBuf, _)| read_call_identity_file(index, path, facts);
    let files: Vec<_> = index.files().iter().collect();
    let paths: Vec<&PathBuf> = files.iter().map(|(path, _)| *path).collect();
    let read: Vec<CallIdentityFileReading> = if super::owner_pin::scan_fans_out() {
        use rayon::prelude::*;
        // A reading asks the member-crate authority for the file's package,
        // which reads manifests through the committed-source overlay. The
        // overlay is per thread, so each pool worker installs the caller's
        // (#19525): without it a worker would read the working-tree manifest
        // in a committed-history check.
        let overlay = crate::analysis::committed_source::current_overlay();
        files
            .into_par_iter()
            .map(|file| {
                crate::analysis::committed_source::with_overlay(overlay.clone(), || read_file(file))
            })
            .collect()
    } else {
        files.into_iter().map(read_file).collect()
    };
    for (path, file) in paths.into_iter().zip(read) {
        let package = file.package;
        remaps.entry(package.clone()).or_insert((false, false));
        if file.includes_source {
            includes.insert(package.clone());
        }
        if file.mounts_outside_directory {
            mounts.insert(package.clone());
        }
        if let Some(in_tests) = file.remap {
            let flags = remaps.entry(package.clone()).or_insert((false, false));
            if in_tests {
                flags.1 = true;
            } else {
                flags.0 = true;
                moves
                    .entry(package.clone())
                    .or_default()
                    .push((path.clone(), file.moves));
            }
        }
        match file.root {
            Some((CrateRootSource::Lib, source)) => libs.entry(package).or_default().push(source),
            Some((CrateRootSource::Main, source)) => mains.entry(package).or_default().push(source),
            None => {}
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
                moved: moves.get(&package).and_then(|declared| {
                    moved_modules::moved_module_segments(index, package.as_deref(), declared)
                }),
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

    /// The memoized production-caller tables, built by `build` on first use.
    pub(super) fn production_caller_links(
        &self,
        build: impl FnOnce() -> super::reach::ProductionCallerLinks,
    ) -> &super::reach::ProductionCallerLinks {
        self.production_caller_links.get_or_init(build)
    }
}

/// Workspace `const`/`static` items by name: file, masked initializer, and
/// the declared `T` of `: T` when the item states one (#8112).
pub(crate) type ConstantTable = BTreeMap<String, Vec<(std::path::PathBuf, String, Option<String>)>>;

/// #19525: pay the whole-index call-identity scan once, before the
/// classify workers start. The first probe to ask otherwise runs it in line
/// on one worker (a scan reached from classification must not fan out,
/// #8756) while every sibling that asks sleeps on the cell until each
/// `#[path]` and `include!` candidate is parsed. Call it on a classify-pool
/// thread before any probe is queued, as
/// [`super::owner_pin::OwnerPinSyntax::prime_workspace_macro_scan`] is. The
/// cell holds what the first consumer would have produced (the per-file
/// readings are independent and folded in index order either way), so no
/// output changes.
pub(in crate::analysis) fn prime_call_identity_shapes(index: &RustIndex) {
    super::owner_pin::with_primed_scan_fan_out(|| {
        index
            .call_identity_memos
            .shapes
            .get_or_init(|| scan_call_identity_shapes(index));
    });
}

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
                moved: None,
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

/// [`shared_owner_call_identity`], or the solo identity when the owner has no
/// same-named rival in its crate: a bare call then settles on the owner
/// exactly when the name in scope is bound to the owner's module (#14466).
pub(in crate::analysis) fn owner_or_solo_call_identity(
    index: &RustIndex,
    owner: &FunctionSummary,
) -> Option<std::sync::Arc<OwnerCallIdentity>> {
    shared_owner_call_identity(index, owner)
        .or_else(|| shared_solo_owner_call_identity(index, owner))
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

/// #14558: decides whether a spelled function path settles on one indexed
/// function, for the fact pass that writes a renaming import's calls as the
/// path they stand for. One identity per free function of a name, built on
/// first ask and owned by the caller. The pass asks while the index is still
/// being built, and the identities fill the index's shared memos as they
/// read (crate shapes, member re-exports), so the pass clears those memos
/// when it is done.
#[derive(Default)]
pub(in crate::analysis) struct SpelledPathIdentities {
    by_name: BTreeMap<String, Vec<OwnerCallIdentity>>,
}

impl SpelledPathIdentities {
    /// Whether the call `module::name(..)`, spelled in `test`, settles on
    /// one indexed free function: the path names that function's module
    /// from the function's own crate, and no same-named definition ripr
    /// could not place competes for it. A path that reaches no placed
    /// definition (a re-export module, a dependency, a module ripr does not
    /// index, a crate layout it cannot classify) does not settle.
    ///
    /// Only a function whose identity tells apart every same-named free
    /// function of its package is offered: a same-named function in the
    /// package's other crate target (a `main.rs` twin of a library
    /// function) has no rival identity of its own to refuse the written
    /// call, so it would take the call by name.
    pub(in crate::analysis) fn settles(
        &mut self,
        index: &RustIndex,
        test: &TestSummary,
        module: &[String],
        name: &str,
    ) -> bool {
        let identities = self.by_name.entry(name.to_string()).or_insert_with(|| {
            let functions = index.functions();
            let same_named: Vec<&FunctionSummary> = functions
                .iter()
                .filter(|function| unraw_identifier(&function.name) == unraw_identifier(name))
                .collect();
            same_named
                .iter()
                .filter(|function| {
                    function.item.container == FunctionContainer::Free && function.item.has_body
                })
                .filter_map(|function| {
                    let identity = OwnerCallIdentity::new_with(
                        function,
                        same_named.iter().copied(),
                        index,
                        true,
                    )?;
                    same_named
                        .iter()
                        .filter(|other| {
                            other.item.container == FunctionContainer::Free
                                && package_key_in(index, &other.file) == identity.owner_package
                                && !(other.file == function.file
                                    && other.start_line == function.start_line)
                        })
                        .all(|other| identity.settles(index, other))
                        .then_some(identity)
                })
                .collect()
        });
        identities
            .iter()
            .any(|identity| identity.resolve_call(test, index, module) == CallTarget::Owner)
    }

    pub(in crate::analysis) fn is_empty(&self) -> bool {
        self.by_name.is_empty()
    }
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

/// Whether every item of `file` is in its text, and no trait or `as _` import
/// in it could redirect an inherent call: the refusals of
/// [`OwnerCallIdentity::binds_entry_type`] that read the test's file alone.
///
/// Imported traits can beat the inherent method during receiver candidate
/// lookup. In particular, `as _` imports are not recorded in NameScopes but
/// still put a trait in scope. #19134: an import that cannot bind the type's
/// name and cannot bring a trait carrying the entry method into scope is fine;
/// `as _` stays refused because it hides which name is bound.
fn file_may_name_entry_type(file: &Path, index: &RustIndex) -> bool {
    use ra_ap_syntax::{AstNode, ast};
    let files = index.files();
    let Some(facts) = files.get(file) else {
        return false;
    };
    if source_may_splice_items(&facts.source, true) {
        return false;
    }
    let Some(snapshot) = index.source_syntax.get(index, file) else {
        return false;
    };
    snapshot.tree().is_some_and(|tree| {
        entry_attributes_preserve_items(index, tree.syntax())
            && !tree.syntax().descendants().any(|node| {
                ast::Trait::can_cast(node.kind())
                    || ast::UseTree::cast(node).is_some_and(|item| {
                        item.rename()
                            .is_some_and(|rename| rename.underscore_token().is_some())
                    })
            })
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
            function.file == helper.file
                && unraw_identifier(&function.name) == unraw_identifier(&helper.name)
                && function.id != helper.id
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
            if unraw_identifier(&function.name) != unraw_identifier(&owner.name)
                || (function.file == owner.file && function.start_line == owner.start_line)
            {
                continue;
            }
            // A free function at the owner's own module path is its `cfg`
            // twin. Only a twin the package's features provably compile out,
            // beside an owner they provably compile in, is no rival. Any
            // other twin may be the arm a test's build binds (`cfg(test)`, a
            // target or an enabled feature), and a twin under a gate the
            // owner shares proves nothing about the owner's own arm; no call
            // spelling can tell the two apart, so the twin stays a rival and
            // the call reads unsettled.
            if function.item.container == FunctionContainer::Free
                && without_duplicate_suffix(&function.id.0) == without_duplicate_suffix(&owner.id.0)
                && super::owner_pin::compiled_out_by_features(index, function)
                && super::owner_pin::compiled_in_by_features(index, owner)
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
        if (rivals.is_empty() && !solo) || package_moves_are_unsettled(index, owner) {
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
        unraw_identifier(&function.name) == unraw_identifier(&self.name)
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
                None => self.resolve_spelled(&[], &scope),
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
    /// name-only behavior; it never becomes `Owner` here. A call through a
    /// renaming import whose path settles on one indexed function is
    /// already written as its path-qualified call when the index is built
    /// (#14558, `facts/renamed_import_calls.rs`, [`SpelledPathIdentities`]),
    /// so it resolves above like the spelled path; only an alias that pass
    /// could not settle reaches this rule.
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
        let plain = unraw_identifier(&self.name);
        for scope in &scopes.scopes {
            if scope
                .block_rename_targets
                .iter()
                .any(|target| unraw_identifier(target) == plain)
            {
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
                if unraw_identifier(original) != plain || !mentions_word(body, &import.bound) {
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
        test_name_scopes(index, test)
    }

    fn test_scope(&self, test: &TestSummary, index: &RustIndex) -> TestScope {
        let scopes = self.name_scopes(test, index);
        // `crate::`, `self::`, `super::` and local modules name the owner's
        // modules only from the owner's own crate: same package, same crate
        // within it.
        // A doc example is its own crate even though its file is the owner's.
        let same_crate = self.owner_crate.is_some()
            && index.doctest_source(test).is_none()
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
        let name = unraw_identifier(&self.name);
        let mut from_globs = Matches::none();
        for scope in &scopes.scopes {
            let base = file_segments.map(|file| join(file, &scope.modules));
            let base = base.as_deref();
            if scope.block_value_bound.contains(name) {
                // Every bare mention runs a block's `const`, `static` or
                // tuple `struct` of the name (#14087).
                return Matches::elsewhere();
            }
            if scope.block_binds(name) || scope.macro_may_bind(name) {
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
                                // Only the first segment is looked up in the
                                // scope, which holds every item of the file, so
                                // it is copied only when that import binds it.
                                let is_this = |binding: &UseBinding| matches!(binding, UseBinding::Path(bound) if *bound == *path);
                                let mut import_scope = Cow::Borrowed(&**scope);
                                if scope.imports.iter().any(|import| {
                                    is_this(&import.binding)
                                        && module.first() == Some(&import.bound)
                                }) {
                                    import_scope
                                        .to_mut()
                                        .imports
                                        .retain(|import| !is_this(&import.binding));
                                }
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
                // shadowing every enclosing module (#22064).
                if !scope.globs.is_empty() {
                    if scope.globs.len() > 1 {
                        return Matches::Any;
                    }
                    let mut body_globs = Matches::none();
                    for glob in &scope.globs {
                        match glob {
                            Some(glob) => {
                                body_globs = body_globs.union(self.matches_module(use_target(
                                    glob,
                                    base,
                                    scope,
                                    crate_names,
                                )));
                            }
                            None => return Matches::Any,
                        }
                    }
                    match body_globs {
                        Matches::Any => return Matches::Any,
                        Matches::Some(set) if set.is_empty() => {}
                        other => return from_globs.union(other),
                    }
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

    /// Whether the test function body's only glob import narrows the owner's
    /// bare name to the owner alone (#22064).
    fn body_single_glob_narrows_to_owner_alone(
        &self,
        test: &TestSummary,
        index: &RustIndex,
    ) -> bool {
        let scope = self.test_scope(test, index);
        let Some(scopes) = scope.scopes.as_deref() else {
            return false;
        };
        let file_segments = scope.file_segments.as_deref();
        let Some(body_scope) = scopes.scopes.iter().find(|scope| scope.fn_body) else {
            return false;
        };
        if body_scope.globs.len() != 1 {
            return false;
        }
        let Some(Some(glob)) = body_scope.globs.first() else {
            return false;
        };
        let base = file_segments.map(|file| join(file, &body_scope.modules));
        let module = use_target(glob, base.as_deref(), body_scope, &scope.crate_names);
        let Matches::Some(set) = self.matches_module(module) else {
            return false;
        };
        set == BTreeSet::from([0])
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

/// The answer `read` gives for the text of the indexed file `file`, read once
/// for the run. Each assertion of each related test asks the same `question` of
/// one file, and an answer walks the whole file. A file the index does not hold
/// answers `true`: every question here is whether the file may get in the way.
pub(super) fn test_file_answer(
    index: &RustIndex,
    file: &Path,
    question: &str,
    read: impl FnOnce(&str) -> bool,
) -> bool {
    let key = (file.to_path_buf(), question.to_string());
    let memo = &index.call_identity_memos.test_file_answers;
    if let Some(known) = memo.borrow().get(&key).copied() {
        return known;
    }
    let answer = index
        .files()
        .get(file)
        .is_none_or(|facts| read(&facts.source));
    memo.borrow().insert(key, answer);
    answer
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

/// [`package_remaps_owner_module_paths`] for a reader that takes module paths
/// from [`definition_module_path_in`] and [`file_module_segments_in`], which
/// give a moved file its real path once every move of the package settles
/// (#21838).
fn package_moves_are_unsettled(index: &RustIndex, owner: &FunctionSummary) -> bool {
    package_remaps_owner_module_paths(index, owner)
        && (under_tests_dir(&owner.file)
            || call_identity_shape(index, package_key_in(index, &owner.file).as_deref())
                .moved
                .is_none())
}

/// The module segments a settled `#[path]` gives `file` (#21838).
fn moved_module_segments_of(index: &RustIndex, file: &Path) -> Option<Vec<String>> {
    call_identity_shape(index, package_key_in(index, file).as_deref())
        .moved
        .as_ref()?
        .get(&super::related_tests::normalize_path(file))
        .cloned()
}

/// Whether `source` invokes `include!` (not `include_str!` or
/// `include_bytes!`, which yield a value and no item). A source that
/// spells an invocation and does not parse cleanly counts.
fn source_includes_a_file(source: &str) -> bool {
    if !spells_include_invocation(source) {
        return false;
    }
    // #13754: pure in the text; a long-lived server keeps the answer.
    static KEPT: std::sync::LazyLock<TextFlagMemo> = std::sync::LazyLock::new(Default::default);
    crate::analysis::process_text_memo::kept_by_text(
        &KEPT,
        source,
        |_| 1,
        || parsed_source_includes_a_file(source),
    )
}

/// [`source_includes_a_file`] for a source that spells an `include`
/// invocation: the parse-based answer.
fn parsed_source_includes_a_file(source: &str) -> bool {
    use ra_ap_syntax::{AstNode, ast};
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

/// Whether the raw text of `source` can hold an `include!` invocation: the
/// word `include` as a whole identifier with `!` as the next token. A raw
/// scan that only decides whether [`source_includes_a_file`] parses: text in
/// a string, a comment or a macro body matches too, and a comment start or
/// any non-ASCII neighbour is read as a possible invocation, so a miss means
/// no token sequence `include !` exists in the file. Most files that mention
/// the word do so in prose or in `include_str!`, and the scan runs over every
/// indexed file of the workspace (#18913).
fn spells_include_invocation(source: &str) -> bool {
    const WORD: &str = "include";
    let bytes = source.as_bytes();
    source.match_indices(WORD).any(|(at, _)| {
        if at
            .checked_sub(1)
            .and_then(|before| bytes.get(before))
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
        {
            return false;
        }
        let next = bytes[at + WORD.len()..]
            .iter()
            .find(|byte| !(byte.is_ascii_whitespace() || **byte == 0x0b));
        next.is_some_and(|byte| matches!(byte, b'!' | b'/') || !byte.is_ascii())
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
    // Asked for one chain hop beside every test of the workspace, and the
    // declaration below is found by walking its whole file.
    let key = format!(
        "private_to_its_crate:{}:{}:{}",
        owner.file.display(),
        owner.start_line,
        owner.id.0
    );
    index
        .call_identity_memos
        .memo_flag(key, || declaration_is_private_to_its_crate(index, owner))
}

/// The declaration half of [`owner_is_private_to_its_crate`].
fn declaration_is_private_to_its_crate(index: &RustIndex, owner: &FunctionSummary) -> bool {
    use ra_ap_syntax::{AstNode, ast, ast::HasVisibility};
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
    // #13754: pure in the text and parsed for every file with a `#[path]`
    // by every index a save builds; a long-lived server keeps the answer.
    static KEPT: std::sync::LazyLock<TextFlagMemo> = std::sync::LazyLock::new(Default::default);
    crate::analysis::process_text_memo::kept_by_text(
        &KEPT,
        source,
        |_| 1,
        || path_attributes_only_select_cfg_alternatives_uncached(source),
    )
}

type TextFlagMemo = crate::analysis::process_text_memo::ProcessTextMemo<(), bool>;

fn path_attributes_only_select_cfg_alternatives_uncached(source: &str) -> bool {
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
/// `..` segment, no absolute or drive path, no backslash in its value
/// (#12771). Such a remap only mounts files below that directory into its integration-test crate, so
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
            let Some(value) = path_attribute_literal(&attr) else {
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

/// The file name a `#[path = "file.rs"]` holds, its escapes read as rustc
/// reads them.
fn path_attribute_literal(attr: &ra_ap_syntax::ast::Attr) -> Option<String> {
    use ra_ap_syntax::{AstNode, AstToken, ast};
    let compact: String = attr.to_string().split_whitespace().collect();
    if !(compact.starts_with("#[path=\"") && compact.ends_with("\"]")) {
        return None;
    }
    let mut literals = attr
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| ast::String::cast(element.into_token()?));
    let literal = literals.next()?;
    literals.next().is_none().then_some(())?;
    literal.value().ok().map(|value| value.into_owned())
}

pub(super) fn has_path_attribute(source: &str) -> bool {
    if !source.contains("path") {
        return false;
    }
    // A bracket in a string (`feature = "a]"`) closes no attribute.
    let masked = crate::analysis::extract::mask_comments_and_strings(source);
    let bytes = masked.as_bytes();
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
                    depth = depth.saturating_sub(1);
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

/// Whether the attribute, with or without its `#[..]`, is `path = ..`, or a
/// `cfg_attr` that introduces it. A `path` argument of another attribute
/// (`utoipa::path(get, path = "/pets")`, `template(path = "x.html")`) moves
/// no module (#23145). An attribute that does not start with its name, such as
/// one with a comment there or a macro's `$name`, keeps the word reading.
fn attribute_sets_path(attribute: &str) -> bool {
    if !attribute_names_path(attribute) {
        return false;
    }
    let inner = attribute.trim_start();
    let inner = inner.strip_prefix('#').map_or(inner, str::trim_start);
    let inner = inner.strip_prefix('!').map_or(inner, str::trim_start);
    let inner = match inner.strip_prefix('[') {
        Some(body) => body.trim_end().strip_suffix(']').unwrap_or(body),
        None => inner,
    }
    .trim_start();
    let name = inner.strip_prefix("r#").unwrap_or(inner);
    let end = name
        .find(|ch: char| !is_ident_char(ch))
        .unwrap_or(name.len());
    match &name[..end] {
        "" => true,
        "path" => crate::analysis::extract::mask_comments_and_strings(&name[end..])
            .trim_start()
            .starts_with('='),
        // rustc refuses `unsafe(path = "x.rs")`, so it proves nothing.
        "unsafe" => true,
        "cfg_attr" => {
            let plain = name.replace("r#cfg_attr", "cfg_attr");
            plain.contains("unsafe")
                || crate::analysis::facts::cfg_predicates::attributes_conditionally_introduce_path(
                    [format!("#[{plain}]")],
                )
        }
        _ => false,
    }
}

/// Whether the attribute text holds `path =` as a whole word.
fn attribute_names_path(attribute: &str) -> bool {
    // A comment may stand before the `=`.
    let attribute = crate::analysis::extract::mask_comments_and_strings(attribute);
    attribute.match_indices("path").any(|(start, _)| {
        let end = start + "path".len();
        if ident_char_before(&attribute, start) {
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
    if let Some(mounted) = mounted_flat_bin(index, &function.file) {
        return module_path_from(mounted.segments, function, false);
    }
    if let Some(segments) = moved_module_segments_of(index, &function.file) {
        return module_path_from(segments, function, false);
    }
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
    if let Some(mounted) = mounted_flat_bin(index, file) {
        return Some(mounted.segments);
    }
    if let Some(segments) = moved_module_segments_of(index, file) {
        return Some(segments);
    }
    match custom_lib_root_reading(index, file) {
        CustomRootReading::Placed(segments) => Some(segments),
        CustomRootReading::Unplaced => None,
        CustomRootReading::NotBelowRoot => file_module_segments(file),
    }
}

/// A flat `src/bin/<name>.rs` read as a module of the one explicit `[[bin]]`
/// root that declares it (#19001).
#[derive(Clone)]
struct MountedFlatBin {
    crate_class: String,
    segments: Vec<String>,
}

/// `src/bin/<name>.rs` is its own crate root only when Cargo discovers it.
/// With `autobins = false` and no target naming it, the file is a module of
/// the declared bin root that holds `mod <name>;` in the same directory, so
/// its module path is `[<name>]` relative to that root, not the empty root
/// path the layout shape gives. Anything less certain (autodiscovery on,
/// several or unresolved parents, a `#[path]` remap, an unreadable manifest)
/// returns `None` and keeps the path-shape reading.
fn mounted_flat_bin(index: &RustIndex, file: &Path) -> Option<MountedFlatBin> {
    if super::related_tests::path_is_absolute_form(file)
        || file.extension().is_none_or(|extension| extension != "rs")
        || file
            .parent()
            .is_none_or(|directory| !directory.ends_with("src/bin"))
    {
        return None;
    }
    index
        .call_identity_memos
        .mounted_flat_bins
        .get_or_build(&file.to_path_buf(), || {
            mounted_flat_bin_uncached(index, file)
        })
        .as_ref()
        .clone()
}

/// [`mounted_flat_bin`] for a `.rs` file directly in a `src/bin` directory,
/// read from the module composition and the package manifest.
fn mounted_flat_bin_uncached(index: &RustIndex, file: &Path) -> Option<MountedFlatBin> {
    let name = file.file_stem()?.to_str()?;
    let context = index.execution_context(file)?;
    let mut roots = context.roots.iter();
    let (Some(root), None) = (roots.next(), roots.next()) else {
        return None;
    };
    let [edge] = context.edges.as_slice() else {
        return None;
    };
    if root == file
        || edge.kind != crate::analysis::facts::SourceRoleProvenanceEdgeKind::Module
        || edge.parent != *root
        || edge.child != file
        || package_remaps_module_paths(index, package_key(file).as_deref())
        || !index.member_crates.is_flat_bin_module_of(file, root)
    {
        return None;
    }
    Some(MountedFlatBin {
        crate_class: format!("bin:{}", root.file_stem()?.to_str()?),
        segments: vec![name.to_string()],
    })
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
pub(super) fn package_key_in(index: &RustIndex, file: &Path) -> Option<String> {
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
    // A same-named item elsewhere in the file (a trait method, a nested `fn`,
    // a foreign declaration) suffixes a free function's id (`shout#1`). Its
    // module path is unchanged; reading it as unplaced let it match every
    // spelled path, so a call of it could not rule out its twin (#20729).
    if without_duplicate_suffix(segments.pop()?) != function.name {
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
    let package = package_key_in(index, &function.file);
    if package_remaps_module_paths(index, package.as_deref())
        || module.iter().any(|segment| {
            module_declaration_is_ambiguous(index, segment, false, package.as_deref())
        })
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
    entry_type_identity(index, owner, EntryMember::RefMethod)
}

/// [`inherent_entry_type_identity`] for an inherent associated function
/// without a `self` receiver (`Version::parse(text)`), which a test reaches
/// through the spelled path `Type::name(..)` rather than a receiver (#5334).
/// The type binding is the same lexical authority; the receiver-dispatch
/// refusal of method names does not apply, since an inherent associated item
/// is selected before any trait item on a `Type::name` path.
pub(super) fn assoc_entry_type_identity(
    index: &RustIndex,
    owner: &FunctionSummary,
) -> Option<OwnerCallIdentity> {
    entry_type_identity(index, owner, EntryMember::AssocFn)
}

fn entry_type_identity(
    index: &RustIndex,
    owner: &FunctionSummary,
    member: EntryMember,
) -> Option<OwnerCallIdentity> {
    let (self_ty, module) = inherent_type_declaration(index, owner, member)?;
    let owner_package = package_key_in(index, &owner.file);
    Some(OwnerCallIdentity {
        name: self_ty.to_owned(),
        owner_crate: Some("lib".to_string()),
        layout: CrateLayout::new(index, owner_package.as_deref()),
        owner_file: owner.file.clone(),
        owner_package,
        definitions: vec![Some(module)],
        memo: Mutex::new(BTreeMap::new()),
    })
}

/// Whether a constructor's qualified return path names the declaration of
/// its impl type. A re-exported sibling may have the same final segment.
pub(super) fn constructor_return_path_names_impl(
    index: &RustIndex,
    constructor: &FunctionSummary,
    path: &str,
) -> bool {
    let Some((qualifier, name)) = path.rsplit_once("::") else {
        return false;
    };
    let Some((self_ty, module)) =
        inherent_type_declaration(index, constructor, EntryMember::AssocFn)
    else {
        return false;
    };
    let segments: Vec<_> = qualifier.split("::").map(str::to_owned).collect();
    name == self_ty && keyword_module(&segments, &module).as_ref() == Some(&module)
}

/// Whether the inherent impl holding `member` belongs to a type other than
/// `type_name`: its header spells a plain name, generic or not, and an
/// unconditional `struct`, `enum` or `union` beside the impl declares that
/// name. Such a declaration is the only thing the name can mean in that
/// scope. An alias (`type Alias = R; impl Alias`), a qualified path and a
/// declaration a `cfg` or an unknown attribute may replace establish nothing.
pub(super) fn inherent_impl_declares_another_type(
    index: &RustIndex,
    member: &FunctionSummary,
    type_name: &str,
) -> bool {
    use crate::analysis::facts::cfg_predicates;
    use ra_ap_syntax::{AstNode, ast, ast::HasName};
    let FunctionContainer::Inherent { self_ty } = &member.item.container else {
        return false;
    };
    let base = self_ty.split('<').next().unwrap_or(self_ty).trim();
    let base = base.trim_start_matches("r#");
    if base == type_name || !super::helper_transfer::is_identifier(base) {
        return false;
    }
    let Some(snapshot) = index.source_syntax.get(index, &member.file) else {
        return false;
    };
    // A macro item can add an inherent member no index sees.
    if index
        .files()
        .get(&member.file)
        .is_none_or(|facts| source_may_splice_items(&facts.source, true))
    {
        return false;
    }
    let Some(scope) = snapshot.declaration(member).and_then(|declaration| {
        declaration
            .syntax()
            .ancestors()
            .find_map(ast::Impl::cast)
            .and_then(|item| item.syntax().parent())
    }) else {
        return false;
    };
    scope.children().any(|node| {
        (ast::Struct::can_cast(node.kind())
            || ast::Enum::can_cast(node.kind())
            || ast::Union::can_cast(node.kind()))
            && ast::AnyHasName::cast(node.clone())
                .and_then(|item| item.name())
                .is_some_and(|name| name.text().trim_start_matches("r#") == base)
            && node.children().filter_map(ast::Attr::cast).all(|attr| {
                let text = attr.syntax().text().to_string();
                match attr.simple_name().as_deref() {
                    Some("cfg") => false,
                    Some("cfg_attr") => cfg_predicates::cfg_attr_cannot_gate_item(&text),
                    // A derive adds items; it never replaces its input.
                    Some("derive") => true,
                    _ => cfg_predicates::attribute_preserves_entry_items(&text),
                }
            })
    })
}

/// Which member shape [`inherent_type_declaration`] accepts.
#[derive(Clone, Copy, PartialEq, Eq)]
enum EntryMember {
    /// A `&self` method that no prelude trait method can shadow.
    RefMethod,
    /// An associated function without a `self` receiver.
    AssocFn,
}

/// Establish the impl type's declaration in the module containing this member.
fn inherent_type_declaration<'a>(
    index: &RustIndex,
    owner: &'a FunctionSummary,
    member: EntryMember,
) -> Option<(&'a str, Vec<String>)> {
    use ra_ap_syntax::AstNode;
    let FunctionContainer::Inherent { self_ty } = &owner.item.container else {
        return None;
    };
    let source = &index.files().get(&owner.file)?.source;
    let owner_snapshot = index.source_syntax.get(index, &owner.file)?;
    if source_may_splice_items(source, true)
        || !entry_attributes_preserve_items(index, owner_snapshot.tree()?.syntax())
    {
        return None;
    }
    // This member can share its opening line with the impl header. Read the
    // indexed function's declaration, including its true byte range.
    let declaration = owner_snapshot.declaration(owner)?;
    let signature = crate::analysis::syntax::fn_signature::signature_of(&declaration);
    let member_fits = match member {
        EntryMember::RefMethod => {
            signature.receiver == Some(crate::analysis::syntax::fn_signature::OwnerReceiver::Ref)
                && !super::owner_pin::method_may_dispatch_through_prelude(&owner.name)
        }
        EntryMember::AssocFn => signature.receiver.is_none() && !owner.item.has_self_param,
    };
    if signature.name != owner.name
        || !member_fits
        || !matches!(&signature.container,
            crate::analysis::syntax::fn_signature::OwnerContainer::Inherent { self_type }
                if self_type == self_ty)
    {
        return None;
    }
    let owner_package = package_key_in(index, &owner.file);
    if !super::helper_transfer::is_identifier(self_ty)
        || package_remaps_module_paths(index, owner_package.as_deref())
        || super::owner_pin::target_root(&owner.file, index, &BTreeSet::new())?
            != library_root_path(owner_package.as_deref())
    {
        return None;
    }
    let module = root_library_member_module_path(index, owner)?;
    if !library_module_path_is_bound(index, owner, &module) {
        return None;
    }
    // A unique spelling alone is insufficient: find the declared type in the
    // impl's own module. Aliases, generics and namesakes remain unestablished.
    let (file, declared) = sole_data_declaration(index, self_ty)?;
    if file != owner.file || declared != module {
        return None;
    }
    Some((self_ty, module))
}

/// Whether `name` reaches the test only through `use super::*;` from the
/// declaration at the file's top level. [`OwnerCallIdentity::resolve_bare`]
/// answers for a value, where a tuple `struct` of the name binds a bare call
/// to itself; a type path `name::..` reads the declaration.
fn super_glob_reaches_own_declaration(scopes: &NameScopes, name: &str) -> bool {
    let name = unraw_identifier(name);
    let mut declared = false;
    for scope in &scopes.scopes {
        let top = scope.modules.is_empty() && !scope.fn_body;
        let declares = scope.defines.contains(name) || scope.value_items.contains(name);
        if scope.block_binds(name)
            || scope.macro_may_bind(name)
            || scope.block_value_bound.contains(name)
            || scope.imports_of(name).next().is_some()
            || (!top && declares)
        {
            return false;
        }
        declared |= top && declares;
    }
    declared
}

/// Whether some `macro_rules!` in `source` has `from_str` among its tokens.
/// The search runs for every entry over the whole workspace, so a file without
/// both words is not parsed.
fn a_macro_writes_from_str(source: &str) -> bool {
    use ra_ap_syntax::{AstNode, ast};
    if !source.contains("macro_rules!") || !source.contains("from_str") {
        return false;
    }
    crate::analysis::syntax::parse_clean_source_file(source).is_none_or(|parse| {
        parse.tree().syntax().descendants().any(|node| {
            ast::MacroRules::can_cast(node.kind()) && node.text().to_string().contains("from_str")
        })
    })
}

/// Whether `function` is written outside every inline module of its file.
fn declared_at_file_top_level(index: &RustIndex, function: &FunctionSummary) -> bool {
    use ra_ap_syntax::{AstNode, ast};
    index
        .source_syntax
        .get(index, &function.file)
        .and_then(|snapshot| {
            snapshot.declaration(function).map(|declaration| {
                !declaration
                    .syntax()
                    .ancestors()
                    .any(|node| ast::Module::can_cast(node.kind()))
            })
        })
        .unwrap_or(false)
}

/// The file and module path of the one unconditional, non-generic `struct`,
/// `enum` or `union` named `name`, when no other named item in the workspace
/// shares the spelling.
fn sole_data_declaration(index: &RustIndex, name: &str) -> Option<(PathBuf, Vec<String>)> {
    use ra_ap_syntax::{AstNode, ast, ast::HasName};
    let self_ty = name;
    let mut found = None;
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
            if found.is_some()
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
            found = Some((file.clone(), join(&file_module_segments(file)?, &inline)));
        }
    }
    found
}

/// The type binding for the `from_str` of the one standard `impl FromStr for
/// T` as a helper-chain entry (#20723). `T` may be declared in another module
/// than the impl (`use super::Size;` beside `impl FromStr for Size`), so the
/// identity names `T`'s own declaration. The caller establishes the standard
/// trait ([`super::related_tests::sole_std_from_str_impl_type`]).
pub(super) fn from_str_entry_type_identity(
    index: &RustIndex,
    entry: &FunctionSummary,
    self_ty: &str,
) -> Option<OwnerCallIdentity> {
    use ra_ap_syntax::AstNode;
    if !super::helper_transfer::is_identifier(self_ty) || entry.item.has_self_param {
        return None;
    }
    let owner_package = package_key_in(index, &entry.file);
    if package_remaps_module_paths(index, owner_package.as_deref()) {
        return None;
    }
    let (file, module) = sole_data_declaration(index, self_ty)?;
    if package_key_in(index, &file) != owner_package
        || module.iter().any(|segment| {
            module_declaration_is_ambiguous(index, segment, true, owner_package.as_deref())
        })
    {
        return None;
    }
    // Both the impl and the type sit in the library. A `cfg` around the
    // `from_str` or an attribute macro in either file leaves it unread; the
    // type's own gate is read by `sole_data_declaration`.
    let entry_snapshot = index.source_syntax.get(index, &entry.file)?;
    let declaration = entry_snapshot.declaration(entry)?;
    for (path, around) in [(&entry.file, Some(declaration.syntax())), (&file, None)] {
        let snapshot = index.source_syntax.get(index, path)?;
        if super::owner_pin::target_root(path, index, &BTreeSet::new())?
            != library_root_path(owner_package.as_deref())
            || !library_declaration_chain_reaches_file(index, path, false)
            || !attributes_leave_declaration_in_place(index, snapshot.tree()?.syntax(), around)
        {
            return None;
        }
    }
    // An item-position macro beside the impl, or a `macro_rules!` anywhere
    // that writes a `from_str`, could add an inherent one the index misses.
    // The impl's module name needs no check of its own: the call spells the
    // type, not that module.
    if source_may_splice_items(&index.files().get(&entry.file)?.source, true)
        || index
            .files()
            .values()
            .any(|facts| a_macro_writes_from_str(&facts.source))
    {
        return None;
    }
    Some(OwnerCallIdentity {
        name: self_ty.to_owned(),
        owner_crate: Some("lib".to_string()),
        layout: CrateLayout::new(index, owner_package.as_deref()),
        owner_file: file,
        owner_package,
        definitions: vec![Some(module)],
        memo: Mutex::new(BTreeMap::new()),
    })
}

/// Whether every attribute in `source` leaves the file's items as written.
/// A `derive` is admitted only as std's own (#19134): `derive` and the
/// derivable trait names are prelude macros, so an import, a
/// `#[macro_use] extern crate` or a local `mod std` can bind them to a
/// procedural macro that emits a trait carrying the entry method's name.
/// [`entry_prelude_macros_are_std`] refuses those. Built-in attributes
/// (`inline`, `repr`, `must_use`, ..) need no such check: rustc rejects a
/// use of one beside a same-named macro in scope (E0659).
/// Whether every attribute of the indexed file `file` keeps its items live
/// ([`entry_attributes_preserve_items`]): the liveness reading the spelled
/// associated-function route applies to its test file, shared with the
/// module-helper route (#5334) so an `#[ignore]` test, a `cfg`-gated item or
/// an inner `cfg` on the crate root relates under neither. An unparsed file
/// is not live.
pub(super) fn file_attributes_preserve_items(index: &RustIndex, file: &Path) -> bool {
    use ra_ap_syntax::AstNode;
    index
        .source_syntax
        .get(index, file)
        .and_then(|snapshot| {
            snapshot
                .tree()
                .map(|tree| entry_attributes_preserve_items(index, tree.syntax()))
        })
        .unwrap_or(false)
}

fn entry_attributes_preserve_items(index: &RustIndex, source: &ra_ap_syntax::SyntaxNode) -> bool {
    entry_attributes_preserve_items_tolerating(index, source, |_| false)
}

/// [`entry_attributes_preserve_items`], also admitting a plain `#[cfg(..)]`
/// that gates neither `declaration` nor anything around it (#20723): an
/// `#[cfg(feature = "std")] impl Error for ..` beside `impl FromStr` leaves
/// the `from_str` a test calls in place.
fn attributes_leave_declaration_in_place(
    index: &RustIndex,
    source: &ra_ap_syntax::SyntaxNode,
    declaration: Option<&ra_ap_syntax::SyntaxNode>,
) -> bool {
    use ra_ap_syntax::AstNode;
    entry_attributes_preserve_items_tolerating(index, source, |attr| {
        attr.simple_name().as_deref() == Some("cfg")
            && attr.syntax().parent().is_some_and(|gated| {
                declaration.is_none_or(|node| !node.ancestors().any(|outer| outer == gated))
            })
    })
}

fn entry_attributes_preserve_items_tolerating(
    index: &RustIndex,
    source: &ra_ap_syntax::SyntaxNode,
    tolerated: impl Fn(&ra_ap_syntax::ast::Attr) -> bool,
) -> bool {
    use ra_ap_syntax::{AstNode, ast};
    let mut derives = false;
    source
        .descendants()
        .filter_map(ast::Attr::cast)
        .all(|attr| {
            let text = attr.syntax().text().to_string();
            if text
                .chars()
                .filter(|ch| !ch.is_whitespace())
                .collect::<String>()
                == "#[test]"
                || crate::analysis::facts::cfg_predicates::attribute_preserves_source_items(&text)
            {
                return true;
            }
            derives |= text.contains("derive");
            crate::analysis::facts::cfg_predicates::attribute_preserves_entry_items(&text)
                || gates_only_an_out_of_line_module(&attr)
                || tolerated(&attr)
        })
        && (!derives || entry_prelude_macros_are_std(index, source))
}

/// The indexed files that can be compiled into a crate with `file`
/// (#19134): those whose resolved module ancestry shares a crate root with
/// `file`'s, plus every file whose ancestry is unresolved. `None`, meaning
/// "cannot be bounded, read every file", when `file`'s own ancestry is
/// unresolved or its package holds a `#[path]` remap or an `include!`, either
/// of which can mount a file the module composition does not show.
pub(super) fn crate_mates<'a>(index: &'a RustIndex, file: &Path) -> Option<CrateMates<'a>> {
    let shape = call_identity_shape(index, package_key_in(index, file).as_deref());
    if shape.remaps_module_paths
        || shape.remaps_test_modules
        || shape.includes_source
        || shape.mounts_outside_directory
    {
        return None;
    }
    let roots_by_file = index
        .call_identity_memos
        .crate_roots_by_file
        .get_or_init(|| {
            index
                .files()
                .iter()
                .map(|(path, _)| {
                    let roots = index
                        .execution_context(path)
                        .map(|context| context.roots)
                        .filter(|roots| !roots.is_empty());
                    (path.clone(), roots)
                })
                .collect()
        });
    let own = roots_by_file.get(file)?.as_ref()?;
    Some(CrateMates { own, roots_by_file })
}

/// See [`crate_mates`].
pub(super) struct CrateMates<'a> {
    own: &'a BTreeSet<PathBuf>,
    roots_by_file: &'a BTreeMap<PathBuf, Option<BTreeSet<PathBuf>>>,
}

impl CrateMates<'_> {
    /// Text equal for two values over one index only when they hold the same
    /// files: the crate roots that decide [`Self::contains`].
    pub(super) fn memo_key(&self) -> String {
        format!("{:?}", self.own)
    }

    pub(super) fn contains(&self, path: &Path) -> bool {
        self.roots_by_file.get(path).is_none_or(|roots| {
            roots
                .as_ref()
                .is_none_or(|roots| roots.iter().any(|root| self.own.contains(root)))
        })
    }
}

/// A plain outer `#[cfg(..)]` on an out-of-line `mod name;` (#19134, semver's
/// `#[cfg(feature = "serde")] mod serde;`). Whether or not the module is
/// compiled, it lives in another file: it cannot redefine the entry type or
/// its inherent method (a second definition does not compile), and a trait it
/// declares reaches a call site only through an import the test file's own
/// checks read. A gate on an inline module, or on any other item, still
/// refuses.
fn gates_only_an_out_of_line_module(attr: &ra_ap_syntax::ast::Attr) -> bool {
    use ra_ap_syntax::{AstNode, ast};
    attr.simple_name().as_deref() == Some("cfg")
        && attr.excl_token().is_none()
        && attr
            .syntax()
            .parent()
            .and_then(ast::Module::cast)
            .is_some_and(|module| module.item_list().is_none())
}

/// Prelude macro names the widened entry attribute list reads as std's.
const ENTRY_PRELUDE_MACROS: &[&str] = &[
    "derive",
    "Clone",
    "Copy",
    "Debug",
    "Default",
    "PartialEq",
    "Eq",
    "PartialOrd",
    "Ord",
    "Hash",
];

/// The path roots a builtin derive may be qualified with or imported from.
/// `alloc` re-exports some of the traits, but it is an ordinary name that
/// crates bind (`use alloc::alloc::alloc;`), so a derive spelled or imported
/// through it is not read as std's.
const DERIVE_ROOTS: &[&str] = &["std", "core"];

/// What one file does to the names in [`ENTRY_PRELUDE_MACROS`].
#[derive(Clone, Copy, Default)]
struct EntryMacroBindings {
    /// A `use`, `extern crate` or `mod` binds a prelude derive name or a
    /// std root to something this scan cannot show is std's own item, or a
    /// `#[macro_use] extern crate` of a non-std crate may inject one.
    rebinds: bool,
    /// A glob import rooted outside std and the workspace (`use dep::*`).
    external_glob: bool,
    /// A glob import rooted at `crate`, `self`, `super`, a module declared
    /// beside the import or the root package.
    internal_glob: bool,
}

/// Flatten one `use` tree into `(segments, is_glob, rename)` leaves. A path
/// with a segment that is not a plain ASCII identifier (a comment between its
/// tokens, a non-ASCII name, generics) sets `unreadable`: the caller cannot
/// tell what it binds and must refuse.
fn collect_use_leaves(
    tree: &ra_ap_syntax::ast::UseTree,
    prefix: &[String],
    out: &mut Vec<(Vec<String>, bool, Option<String>)>,
    unreadable: &mut bool,
) {
    use ra_ap_syntax::{AstNode, ast::HasName};
    let mut segments = prefix.to_vec();
    if let Some(path) = tree.path() {
        let text: String = path
            .syntax()
            .text()
            .to_string()
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect();
        for segment in text.split("::").filter(|segment| !segment.is_empty()) {
            let segment = segment.trim_start_matches("r#");
            if !super::helper_transfer::is_identifier(segment) {
                *unreadable = true;
                return;
            }
            segments.push(segment.to_string());
        }
    }
    if let Some(list) = tree.use_tree_list() {
        for child in list.use_trees() {
            collect_use_leaves(&child, &segments, out, unreadable);
        }
        return;
    }
    let rename = tree.rename().map(|rename| {
        rename
            .name()
            .map(|name| name.text().trim_start_matches("r#").to_string())
            .unwrap_or_else(|| "_".to_string())
    });
    out.push((segments, tree.star_token().is_some(), rename));
}

/// Whether the module that holds `item` declares a module named `root`.
fn declares_module_beside(item: &ra_ap_syntax::ast::Use, root: &str) -> bool {
    use ra_ap_syntax::{AstNode, ast, ast::HasName};
    item.syntax()
        .parent()
        .into_iter()
        .flat_map(|list| list.children())
        .filter_map(ast::Module::cast)
        .filter_map(|module| module.name())
        .any(|name| name.text().trim_start_matches("r#") == root)
}

/// The names a `use` path may start with to reach the package the root manifest
/// names, none when a file of the workspace may define derives.
fn workspace_glob_roots(index: &RustIndex) -> BTreeSet<String> {
    let writes_derives = index
        .files()
        .iter()
        .any(|(_, facts)| facts.data().source.contains("proc_macro_derive"));
    if writes_derives {
        return BTreeSet::new();
    }
    index
        .package_names
        .iter()
        .map(|name| name.replace('-', "_"))
        .collect()
}

fn entry_macro_bindings(
    source: &ra_ap_syntax::SyntaxNode,
    packages: &BTreeSet<String>,
) -> EntryMacroBindings {
    use ra_ap_syntax::{AstNode, ast, ast::HasAttrs, ast::HasName};
    let mut found = EntryMacroBindings::default();
    for node in source.descendants() {
        if let Some(module) = ast::Module::cast(node.clone()) {
            if module
                .name()
                .is_none_or(|name| DERIVE_ROOTS.contains(&name.text().trim_start_matches("r#")))
            {
                found.rebinds = true;
            }
        } else if let Some(extern_crate) = ast::ExternCrate::cast(node.clone()) {
            let target = extern_crate
                .name_ref()
                .map(|name| name.text().trim_start_matches("r#").to_string());
            let bound = match extern_crate.rename() {
                Some(rename) => rename
                    .name()
                    .map(|name| name.text().trim_start_matches("r#").to_string()),
                None => target.clone(),
            };
            let Some(target) = target else {
                found.rebinds = true;
                continue;
            };
            let macro_use = extern_crate
                .attrs()
                .any(|attr| attr.syntax().text().to_string().contains("macro_use"));
            if (macro_use && !DERIVE_ROOTS.contains(&target.as_str()))
                || bound.as_deref().is_some_and(|bound| {
                    ENTRY_PRELUDE_MACROS.contains(&bound)
                        || (DERIVE_ROOTS.contains(&bound) && bound != target)
                })
            {
                found.rebinds = true;
            }
        } else if let Some(item) = ast::Use::cast(node) {
            let mut leaves = Vec::new();
            let mut unreadable = false;
            match item.use_tree() {
                Some(tree) => collect_use_leaves(&tree, &[], &mut leaves, &mut unreadable),
                None => unreadable = true,
            }
            found.rebinds |= unreadable;
            for (segments, glob, rename) in leaves {
                let root = segments.first().map(String::as_str).unwrap_or("");
                let std_rooted = DERIVE_ROOTS.contains(&root);
                if glob {
                    if std_rooted {
                    } else if matches!(root, "crate" | "self" | "super")
                        || packages.contains(root)
                        || declares_module_beside(&item, root)
                    {
                        found.internal_glob = true;
                    } else {
                        found.external_glob = true;
                    }
                    continue;
                }
                let mut item_path = segments.as_slice();
                while item_path.len() > 1 && item_path.last().is_some_and(|last| last == "self") {
                    item_path = &item_path[..item_path.len() - 1];
                }
                let Some(last) = item_path.last().map(String::as_str) else {
                    found.rebinds = true;
                    continue;
                };
                let bound = rename.as_deref().unwrap_or(last);
                if bound == "_" {
                    continue;
                }
                if DERIVE_ROOTS.contains(&bound) {
                    // `use std;` and `use std::{self};` bind the root to itself.
                    if rename.is_some() || item_path.len() != 1 {
                        found.rebinds = true;
                    }
                } else if ENTRY_PRELUDE_MACROS.contains(&bound)
                    && (rename.is_some() || !std_rooted || item_path.len() < 2)
                {
                    found.rebinds = true;
                }
            }
        }
    }
    found
}

/// Whether `derive` and the builtin derive names read in `source` are std's
/// own macros: no indexed file rebinds one of them (or a std root), `source`
/// holds no glob import of a foreign crate, and a glob of the workspace's own
/// in `source` has no foreign glob in an indexed file to relay. A file with no
/// syntax tree refuses. A derive that a glob brings in unseen does not compile:
/// its name is ambiguous with the standard one (E0659).
pub(super) fn entry_prelude_macros_are_std(
    index: &RustIndex,
    source: &ra_ap_syntax::SyntaxNode,
) -> bool {
    let (workspace_rebinds, workspace_external_glob, packages) = index
        .call_identity_memos
        .entry_prelude_macro_shape
        .get_or_init(|| {
            // Cargo can bind `core` (or, in a `no_std` crate, `std`) to
            // another package: `core = { package = "my_macros" }`. No source
            // file shows that, so the manifests above each indexed file are
            // read; an index with no workspace root cannot rule it out.
            let mut rebinds = match index.drop_in_manifests.root() {
                Some(root) => {
                    let directories: BTreeSet<&Path> = index
                        .files()
                        .iter()
                        .filter_map(|(file, _)| file.parent())
                        .collect();
                    directories.into_iter().any(|directory| {
                        let probe = directory.join("lib.rs");
                        DERIVE_ROOTS.iter().any(|krate| {
                            crate::analysis::facts::rebound_assertion_roots::manifest_rebinds_root(
                                root, &probe, krate,
                            )
                        })
                    })
                }
                None => true,
            };
            let mut external_glob = false;
            let packages = workspace_glob_roots(index);
            for (file, _) in index.files().iter() {
                let found = index
                    .source_syntax
                    .get(index, file)
                    .and_then(|snapshot| snapshot.tree())
                    .map(|tree| {
                        use ra_ap_syntax::AstNode;
                        entry_macro_bindings(tree.syntax(), &packages)
                    });
                match found {
                    Some(found) => {
                        rebinds |= found.rebinds;
                        external_glob |= found.external_glob;
                    }
                    None => rebinds = true,
                }
            }
            (rebinds, external_glob, packages)
        });
    if *workspace_rebinds {
        return false;
    }
    let local = entry_macro_bindings(source, packages);
    !local.external_glob && (!local.internal_glob || !*workspace_external_glob)
}

/// A syntactic data declaration cannot establish an import's kind if a cfg,
/// rewriting attribute or another declaration/import can select a trait there.
fn entry_data_declaration_is_unambiguous(node: &ra_ap_syntax::SyntaxNode) -> bool {
    use ra_ap_syntax::{AstNode, ast};
    if !crate::analysis::syntax::supported_entry_item_context(node)
        || node.ancestors().any(|ancestor| {
            ancestor.children().filter_map(ast::Attr::cast).any(|attr| {
                match attr.simple_name().as_deref() {
                    Some("cfg") => true,
                    // #19134: a `cfg_attr` whose every introduced attribute is
                    // item-preserving (`no_std`, `feature(..)`, `doc(..)`, lints,
                    // builtin derives, ..) cannot gate the item away or rewrite it.
                    Some("cfg_attr") => {
                        !crate::analysis::facts::cfg_predicates::cfg_attr_cannot_gate_item(
                            &attr.syntax().text().to_string(),
                        )
                    }
                    _ => false,
                }
            })
        })
    {
        return false;
    }
    data_declaration_name_is_unambiguous_with(node, true)
}

/// Same-scope declaration/import authority only. Callers separately establish
/// whether this item's attributes and enclosing context preserve its kind.
pub(super) fn data_declaration_name_is_unambiguous(node: &ra_ap_syntax::SyntaxNode) -> bool {
    data_declaration_name_is_unambiguous_with(node, false)
}

/// `extern_crates_by_name` (#19134): a sibling `extern crate NAME [as ALIAS];`
/// only competes for the declaration's name when it binds that name, and a
/// `#[macro_use]` one still refuses (it injects macros). Without it every
/// sibling `extern crate` refuses.
fn data_declaration_name_is_unambiguous_with(
    node: &ra_ap_syntax::SyntaxNode,
    extern_crates_by_name: bool,
) -> bool {
    use ra_ap_syntax::{AstNode, ast, ast::HasAttrs, ast::HasName};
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
        if let Some(extern_crate) = ast::ExternCrate::cast(item.clone()) {
            if !extern_crates_by_name {
                return false;
            }
            // Textual, so `#[cfg_attr(all(), macro_use)]` counts too.
            let has_macro_use = extern_crate
                .attrs()
                .any(|attr| attr.syntax().text().to_string().contains("macro_use"));
            let bound = extern_crate
                .rename()
                .map(|rename| {
                    rename
                        .name()
                        .map(|name| name.text().trim_start_matches("r#").to_string())
                        .unwrap_or_else(|| "_".to_string())
                })
                .or_else(|| {
                    extern_crate
                        .name_ref()
                        .map(|name| name.text().trim_start_matches("r#").to_string())
                });
            return !has_macro_use && bound.is_some_and(|bound| bound != spelling);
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

/// An import rooted at `std`/`core`/`alloc` whose item cannot be a trait with
/// a method named `method` (#19134): a lowercase item (module, function,
/// macro), a constant, a known std data type, or a known std trait whose
/// methods exclude `method`. A trait that is in scope with a by-value
/// `self` method of the entry's name would run before the inherent `&self`
/// method, so an unknown or unlisted CamelCase item is refused.
fn std_import_cannot_redirect(path: &[String], scope: &NameScope, method: &str) -> bool {
    let Some(root) = path.first().map(String::as_str) else {
        return false;
    };
    if !matches!(root, "std" | "core" | "alloc")
        || scope.defines.contains(root)
        || scope.child_modules.contains(root)
        || scope.block_binds(root)
        || scope.imports_of(root).next().is_some()
    {
        return false;
    }
    let mut item = path;
    while item.last().is_some_and(|last| last == "self") {
        item = &item[..item.len() - 1];
    }
    let Some(last) = item.last().map(String::as_str) else {
        return false;
    };
    if last == "*" || item.len() < 2 {
        return false;
    }
    let first = last.chars().next().unwrap_or('_');
    if first.is_lowercase() || first == '_' {
        return true;
    }
    if last
        .chars()
        .all(|ch| ch.is_uppercase() || ch.is_ascii_digit() || ch == '_')
        && last.len() > 1
    {
        return true;
    }
    const STD_DATA_TYPES: &[&str] = &[
        "HashMap",
        "HashSet",
        "BTreeMap",
        "BTreeSet",
        "VecDeque",
        "BinaryHeap",
        "LinkedList",
        "Rc",
        "Arc",
        "Weak",
        "RefCell",
        "Cell",
        "Mutex",
        "RwLock",
        "OnceCell",
        "OnceLock",
        "Duration",
        "Instant",
        "SystemTime",
        "PathBuf",
        "Path",
        "String",
        "Vec",
        "Box",
        "Cow",
        "PhantomData",
        "Wrapping",
        "Ordering",
        "Option",
        "Result",
        "NonZeroU32",
        "NonZeroU64",
        "NonZeroUsize",
        "DefaultHasher",
        "RandomState",
        "ParseIntError",
        "ParseFloatError",
        "Utf8Error",
        "FromUtf8Error",
        "Entry",
        "Reverse",
    ];
    if STD_DATA_TYPES.contains(&last) {
        return true;
    }
    let parent = item.get(item.len().wrapping_sub(2)).map(String::as_str);
    match (parent, last) {
        (Some("hash"), "Hash") => !matches!(method, "hash" | "hash_slice"),
        (Some("hash"), "Hasher") => !(method == "finish" || method.starts_with("write")),
        (Some("hash"), "BuildHasher") => !matches!(method, "build_hasher" | "hash_one"),
        (Some("fmt"), "Display" | "Debug") => method != "fmt",
        _ => false,
    }
}

impl OwnerCallIdentity {
    /// Whether a glob import in the test file can bring neither a trait nor
    /// this type's name into scope (#19134): `use crate::NAME::*` or
    /// `use self::NAME::*` at the root of an integration-test crate root file,
    /// where `mod NAME;` resolves to exactly one indexed file and that file
    /// declares no trait, no module, no re-export (a `use` with a visibility),
    /// no `extern crate`, no macro and no item of this type's name, under
    /// item-preserving attributes only. Its private imports are not visible
    /// to the parent's glob. Every other glob refuses: a trait in scope with a
    /// by-value method of the entry's name would run before the inherent
    /// `&self` method.
    fn glob_imports_no_trait_or_type(
        &self,
        prefix: &[String],
        scope: &NameScope,
        test: &TestSummary,
        index: &RustIndex,
    ) -> bool {
        use ra_ap_syntax::{AstNode, ast, ast::HasName, ast::HasVisibility};
        let [root, module] = prefix else {
            return false;
        };
        if !matches!(root.as_str(), "crate" | "self")
            || !scope.modules.is_empty()
            || scope.fn_body
            || !scope.child_modules.contains(module)
            || !integration_test_root(index, &test.file)
            || index.execution_context(&test.file).is_none_or(|context| {
                context.roots.len() != 1 || !context.roots.contains(&test.file)
            })
        {
            return false;
        }
        // The helper module may be shared by several test crates (`mod util;`
        // in each `tests/*.rs`), so read the edges this file declares.
        let mut children = index
            .execution_module_parents
            .iter()
            .flat_map(|parents| parents.iter())
            .filter(|(_, edges)| {
                edges.iter().any(|edge| {
                    edge.kind == crate::analysis::facts::SourceRoleProvenanceEdgeKind::Module
                        && edge.parent == test.file
                        && super::owner_pin::module_declaration_name(&edge.declaration).as_deref()
                            == Some(module.as_str())
                })
            })
            .map(|(child, _)| child.clone());
        let (Some(child), None) = (children.next(), children.next()) else {
            return false;
        };
        let Some(facts) = index.files().get(&child) else {
            return false;
        };
        if source_may_splice_items(&facts.source, true) {
            return false;
        }
        let Some(tree) = index
            .source_syntax
            .get(index, &child)
            .and_then(|snapshot| snapshot.tree())
        else {
            return false;
        };
        entry_attributes_preserve_items(index, tree.syntax())
            && tree.syntax().descendants().all(|node| {
                if ast::Trait::can_cast(node.kind())
                    || ast::Module::can_cast(node.kind())
                    || ast::ExternCrate::can_cast(node.kind())
                {
                    return false;
                }
                if let Some(item) = ast::Use::cast(node.clone()) {
                    return item.visibility().is_none();
                }
                ast::Item::can_cast(node.kind())
                    .then(|| ast::AnyHasName::cast(node))
                    .flatten()
                    .and_then(|item| item.name())
                    .is_none_or(|name| {
                        unraw_identifier(name.text()) != unraw_identifier(&self.name)
                    })
            })
    }

    pub(super) fn binds_inherent_entry_type(
        &self,
        test: &TestSummary,
        index: &RustIndex,
        method: &str,
    ) -> bool {
        self.binds_entry_type(test, index, method, false, true, None)
    }

    /// [`Self::binds_inherent_entry_type`] for a receiver whose type a test
    /// factory's declared return type already gives (#5330): the test file
    /// need not name the type, but its imports and traits must still leave the
    /// method alone.
    pub(super) fn leaves_factory_receiver_method(
        &self,
        test: &TestSummary,
        index: &RustIndex,
        method: &str,
    ) -> bool {
        self.binds_entry_type(test, index, method, false, false, None)
    }

    /// [`Self::binds_inherent_entry_type`] for a spelled associated-function
    /// path `Type::name(..)` (#5334). An inherent associated item is chosen
    /// before any trait item on such a path, so an import that leaves the
    /// type's name alone cannot redirect the call, whatever it brings into
    /// scope; only the type's own binding is read.
    pub(super) fn binds_assoc_entry_type(
        &self,
        test: &TestSummary,
        index: &RustIndex,
        method: &str,
    ) -> bool {
        self.binds_entry_type(test, index, method, true, true, None)
    }

    /// [`Self::binds_assoc_entry_type`] for the `from_str` of `impl FromStr
    /// for T` (#20723). `#[cfg(test)] mod tests { use super::*; }` beside a
    /// top-level impl also binds `T`: the glob names the module the impl is
    /// written in, where `T` can only be this crate's type (the orphan rule
    /// refuses a foreign one).
    pub(super) fn binds_from_str_entry_type(
        &self,
        test: &TestSummary,
        index: &RustIndex,
        entry: &FunctionSummary,
    ) -> bool {
        let own_file = (test.file == entry.file && declared_at_file_top_level(index, entry))
            .then_some(entry.file.as_path());
        self.binds_entry_type(test, index, &entry.name, true, true, own_file)
    }

    fn binds_entry_type(
        &self,
        test: &TestSummary,
        index: &RustIndex,
        method: &str,
        assoc_path: bool,
        names_type: bool,
        parent_glob_file: Option<&Path>,
    ) -> bool {
        use ra_ap_syntax::{AstNode, ast, ast::HasName};
        // The file's own refusals read all of it, and every test of the file
        // asks, so they are answered once per file.
        let settles = index.call_identity_memos.memo_flag(
            format!("entry_type_file_settles:{}", test.file.display()),
            || file_may_name_entry_type(&test.file, index),
        );
        if !settles {
            return false;
        }
        let context = self.test_scope(test, index);
        let Some(scopes) = context.scopes.as_deref() else {
            return false;
        };
        // #5334: the spelled path names the type through an import root that
        // the package name or a dependency key could bind to another crate
        // (`[lib] name`, `sv = { package = "other" }`); only a package whose
        // manifest leaves the root unambiguous reads it as its own library.
        if assoc_path
            && !index
                .member_crates
                .import_names_are_plain(&self.owner_file, &context.crate_names.names)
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
            if scope.block_globs
                || !scope.block_bindings.is_empty()
                || !scope.globs.iter().all(|glob| {
                    glob.as_deref().is_some_and(|prefix| {
                        parent_glob_file.is_some()
                            && matches!(prefix, [only] if only == "super")
                            && scope.modules.len() == 1
                            && !scope.fn_body
                            || self.glob_imports_no_trait_or_type(prefix, scope, test, index)
                    })
                })
            {
                return false;
            }
            let base = context
                .file_segments
                .as_deref()
                .map(|file| join(file, &scope.modules));
            for import in &scope.imports {
                let (UseBinding::Path(path) | UseBinding::Renamed(path)) = &import.binding else {
                    return false;
                };
                let resolves_to_data_type =
                    use_target(path, base.as_deref(), scope, &context.crate_names)
                        .is_some_and(|resolved| data_types.contains(&resolved));
                if matches!(import.binding, UseBinding::Path(_)) && resolves_to_data_type {
                    continue;
                }
                // #19134: any other import must provably leave the type's name
                // and the entry method alone. A renamed data type may keep its
                // rename (a data type carries no trait method).
                if unraw_identifier(&import.bound) == unraw_identifier(&self.name)
                    || import.conditional
                {
                    return false;
                }
                if resolves_to_data_type
                    || assoc_path
                    || std_import_cannot_redirect(path, scope, method)
                {
                    continue;
                }
                return false;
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
        !names_type
            || parent_glob_file.is_some() && super_glob_reaches_own_declaration(scopes, &self.name)
            || self.target_of(&self.resolve_bare(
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
pub(in crate::analysis) fn root_library_item_module_path(
    index: &RustIndex,
    function: &FunctionSummary,
) -> Option<Vec<String>> {
    let module = definition_module_path(function)?;
    if module.is_empty() {
        return Some(module);
    }
    let package = package_key_in(index, &function.file);
    if package_remaps_module_paths(index, package.as_deref())
        || module.iter().any(|segment| {
            module_declaration_is_ambiguous(index, segment, false, package.as_deref())
        })
    {
        return None;
    }
    Some(module)
}

/// The default library root of the package `package` (`src/lib.rs` of the
/// root package, `<member>/src/lib.rs` of a workspace member, #20001).
pub(super) fn library_root_path(package: Option<&str>) -> PathBuf {
    match package {
        Some(package) => PathBuf::from(format!("{package}src/lib.rs")),
        None => PathBuf::from("src/lib.rs"),
    }
}

/// Whether `source` may splice or generate items this scan does not read: it
/// does not parse cleanly, defines a macro, invokes an `include`-family macro
/// (however its tokens are spaced or commented) or invokes any macro in item
/// position (when `item_position_macros`). Read from the syntax tree, so `include /* c */ !(..)` counts.
pub(super) fn source_may_splice_items(source: &str, item_position_macros: bool) -> bool {
    source_may_splice_items_in(source, item_position_macros, false)
}

fn source_may_splice_flags_discriminator(
    item_position_macros: bool,
    native_host_build: bool,
) -> usize {
    (usize::from(item_position_macros)) | (usize::from(native_host_build) << 1)
}

/// The syntax-tree scan behind [`source_may_splice_items_in`].
fn source_may_splice_items_compute(
    source: &str,
    item_position_macros: bool,
    native_host_build: bool,
) -> bool {
    use ra_ap_syntax::{AstNode, ast};
    #[cfg(test)]
    SOURCE_MAY_SPLICE_ITEM_WALKS.with(|walks| walks.set(walks.get() + 1));
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(source) else {
        return true;
    };
    parse.tree().syntax().descendants().any(|node| {
        if native_host_build
            && (ast::MacroRules::can_cast(node.kind())
                || ast::MacroDef::can_cast(node.kind())
                || ast::MacroCall::can_cast(node.kind()))
            && crate::analysis::syntax::native_host_items::compiled_out_on_native_host(&node)
        {
            return false;
        }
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

/// [`source_may_splice_items`] for a test target file. With
/// `native_host_build` (a plain `cargo test` builds the target for the host,
/// #17399), a macro definition or call that a native host build does not
/// compile (`#[cfg(target_family = "wasm")]
/// wasm_bindgen_test_configure!(run_in_browser);`) splices nothing (#17829).
pub(super) fn source_may_splice_items_in(
    source: &str,
    item_position_macros: bool,
    native_host_build: bool,
) -> bool {
    let discriminator =
        source_may_splice_flags_discriminator(item_position_macros, native_host_build);
    crate::analysis::syntax::run_memo::memoize(
        crate::analysis::syntax::run_memo::Product::SourceMaySpliceItems,
        discriminator,
        source,
        || source_may_splice_items_compute(source, item_position_macros, native_host_build),
    )
}

#[cfg(test)]
thread_local! {
    /// Whole-file walks [`source_may_splice_items_compute`] ran on this thread.
    static SOURCE_MAY_SPLICE_ITEM_WALKS: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(in crate::analysis) fn source_may_splice_item_walks_for_test() -> usize {
    SOURCE_MAY_SPLICE_ITEM_WALKS.with(|walks| walks.get())
}

#[cfg(test)]
pub(in crate::analysis) fn reset_source_may_splice_item_walks_for_test() {
    SOURCE_MAY_SPLICE_ITEM_WALKS.with(|walks| walks.set(0));
}

/// Whether every segment of the entry's definition module path is bound by
/// exactly one unconditional, un-remapped library declaration (binary roots are
/// ignored), so `<lib>::<path>` names the file the entry was read from.
pub(super) fn library_module_path_is_bound(
    index: &RustIndex,
    function: &FunctionSummary,
    module: &[String],
) -> bool {
    let package = package_key_in(index, &function.file);
    module
        .iter()
        .all(|segment| !module_declaration_is_ambiguous(index, segment, true, package.as_deref()))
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
    let package = package_key_in(index, file);
    declaration_chain_reaches_file(
        index,
        file,
        &library_root_path(package.as_deref()),
        ChainWalk::Library(unit_test_module),
        false,
    )
}

/// How a declaration chain treats `cfg` gates on the modules it crosses.
#[derive(Clone, Copy)]
enum ChainWalk {
    /// Library reading: every `cfg` refuses, except the one bare
    /// `#[cfg(test)]` the unit-test-module form allows on its last link.
    Library(bool),
    /// Same-crate caller reading (#19954 review): a gate established for the
    /// caller's build (`cfg(all())`, `cfg(test)` for a unit-test caller)
    /// does not gate the chain for it; a gate known off for that build or
    /// unknown still refuses.
    CallerBuild(bool),
}

/// [`library_declaration_chain_reaches_file`] from the owner's own crate
/// root (#19954 review): a binary root (`src/main.rs`, `src/bin/<name>.rs`)
/// or a workspace member's library root starts the walk, not `src/lib.rs`
/// of the workspace root package.
pub(super) fn declaration_chain_reaches_file_for_caller(
    index: &RustIndex,
    file: &Path,
    root: &Path,
    in_test_build: bool,
) -> bool {
    declaration_chain_reaches_file(
        index,
        file,
        root,
        ChainWalk::CallerBuild(in_test_build),
        false,
    )
}

/// The strict (external-caller) chain from the owner's own crate root.
pub(super) fn declaration_chain_reaches_file_from_root(
    index: &RustIndex,
    file: &Path,
    root: &Path,
) -> bool {
    declaration_chain_reaches_file(index, file, root, ChainWalk::Library(false), true)
}

/// Walk from `root` (`src/lib.rs` of the file's package) to `file`. With
/// `refuse_file_cfg`, a file the walk loads (the root and every intermediate
/// module file, not `file` itself) that carries an inner `cfg`/`cfg_attr`
/// refuses too.
fn declaration_chain_reaches_file(
    index: &RustIndex,
    file: &Path,
    root: &Path,
    walk: ChainWalk,
    refuse_file_cfg: bool,
) -> bool {
    use ra_ap_syntax::{AstNode, ast, ast::HasModuleItem, ast::HasName};
    let Some(segments) = file_module_segments(file) else {
        return false;
    };
    let target = super::related_tests::normalize_path(file);
    let mut current = root.to_path_buf();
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
            if refuse_file_cfg && super::owner_pin::has_cfg_attr(&parse.tree()) {
                return false;
            }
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
        let established_for_caller = |item: &dyn ast::HasAttrs, in_test_build: bool| {
            ast::attrs_including_inner(item).all(|attr| {
                crate::analysis::cfg_predicates::attribute_build_availability(
                    &attr.syntax().text().to_string(),
                    in_test_build,
                ) == Some(true)
            })
        };
        let gated = match walk {
            ChainWalk::Library(unit_test_module) => {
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
                super::owner_pin::has_cfg_attr(declaration) && !bare_cfg_test
            }
            ChainWalk::CallerBuild(in_test_build) => {
                !established_for_caller(declaration, in_test_build)
            }
        };
        if gated
            || ast::HasAttrs::attrs(declaration)
                .any(|attr| has_path_attribute(&attr.syntax().text().to_string()))
        {
            return false;
        }
        if let Some(items) = declaration.item_list() {
            let inline_refused = match walk {
                ChainWalk::Library(unit_test_module) => {
                    unit_test_module || super::owner_pin::has_cfg_attr(&items)
                }
                ChainWalk::CallerBuild(in_test_build) => {
                    !established_for_caller(&items, in_test_build)
                }
            };
            if inline_refused {
                return false;
            }
            inline_path.push(segment.clone());
            container = Some(items.items().collect());
            continue;
        }
        let normalized = super::related_tests::normalize_path(&current);
        let mut directory = match normalized.rsplit_once('/') {
            Some((directory, name))
                if name == "lib.rs" || name == "mod.rs" || name == "main.rs" =>
            {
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
fn module_declaration_is_ambiguous(
    index: &RustIndex,
    segment: &str,
    library_only: bool,
    package: Option<&str>,
) -> bool {
    // A pure function of the index sources that reads and parses every
    // indexed file: asked once per (segment, form) per index, not once per
    // test call of a hop's caller (#5334 measurement: the module-helper hop
    // multiplied the asks by every test that calls the helper).
    index.call_identity_memos.memo_flag(
        format!("module_ambiguous:{library_only}:{segment}:{package:?}"),
        || module_declaration_is_ambiguous_uncached(index, segment, library_only, package),
    )
}

fn module_declaration_is_ambiguous_uncached(
    index: &RustIndex,
    segment: &str,
    library_only: bool,
    package: Option<&str>,
) -> bool {
    use ra_ap_syntax::{AstNode, ast, ast::HasName};
    let mut declarations = 0usize;
    // #19134: a package file outside `src/` (a bench, an example, a fuzz
    // target, the build script) is its own crate. It can declare a module of
    // the library or binary only through a `#[path]` remap or an `include!`,
    // so without either its item-position macros (`criterion_group!`,
    // `fuzz_target!`) and its own `mod` items cannot touch these modules.
    // #20001: only the function's own package counts, so a same-named module
    // declared in another workspace member neither satisfies nor ambiguates
    // this package's path.
    let shape = call_identity_shape(index, package);
    let src_confined = !(shape.remaps_module_paths
        || shape.remaps_test_modules
        || shape.includes_source
        || shape.mounts_outside_directory);
    for (path, facts) in index.files().iter() {
        if package_key_in(index, path).as_deref() != package || under_tests_dir(path) {
            continue;
        }
        // The library-only form (an imported entry) ignores binary roots: a
        // binary that also declares the module does not rebind the library's.
        let normalized = super::related_tests::normalize_path(path);
        let body = src_body(&normalized);
        if src_confined && body.is_none() {
            continue;
        }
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
        // A flat `src/bin/<name>.rs` that its one declared bin root mounts is
        // that bin crate's module (#19001).
        if let Some(mounted) = mounted_flat_bin(index, file) {
            return CrateClass::Crate(mounted.crate_class);
        }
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
        let Some(first) =
            file_module_segments_in(index, file).and_then(|segments| segments.first().cloned())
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
/// gives `a`, and so does `mod a { mod b; }`. `None` when the scan may miss
/// a top-level one (a top-level item macro, a parse error) or the root
/// `include!`s another file, which may declare more. A body macro
/// (`log::info!` in `fn main`) can only declare a module local to its
/// function, never a crate-level one, so it does not count.
fn declared_first_segments(source: &str) -> Option<BTreeSet<String>> {
    let scan = rust_module_tree_scan(source);
    if !scan.root_modules_complete {
        return None;
    }
    // An item macro inside an inline module may declare file modules under
    // that module's name, so the root owns the name (#20729).
    let mut names: BTreeSet<String> = scan.macro_module_roots.into_iter().collect();
    for edge in scan.edges {
        match edge {
            RustModuleTreeEdge::Default { inline, name } => {
                names.insert(inline.into_iter().next().unwrap_or(name));
            }
            RustModuleTreeEdge::Path(_)
            | RustModuleTreeEdge::BlockPath { .. }
            | RustModuleTreeEdge::InlinePath { .. }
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
pub(in crate::analysis) fn integration_test_root(index: &RustIndex, file: &Path) -> bool {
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

/// Whether `text` calls `name` only as a function of a module
/// (`crate::pricing::name(..)`), so no call on it can run an associated
/// function or a method of that name (#14508).
pub(in crate::analysis) fn calls_only_a_module_function(text: &str, name: &str) -> bool {
    let sites = call_sites(text, name, true);
    !sites.is_empty()
        && sites.iter().all(|(qualifier, is_method)| {
            !is_method
                && qualifier
                    .as_ref()
                    .is_some_and(|segments| !segments.is_empty() && !names_a_type(segments))
        })
}

/// The type each call of `name` in `body` is path-qualified to (#19631):
/// the last segment of `T::name(..)` / `a::T::name(..)`, one per call site.
/// `None` when any site is a bare call, a method call (`x.name(..)`), or a
/// qualifier this scan cannot read (`<T as Tr>::name`, a generic segment),
/// since then the call may name any same-named function, and when the name
/// is mentioned anywhere else (a path not called in place, a nested `fn
/// name`). Comments and strings are masked.
pub(in crate::analysis) fn path_qualified_call_types(
    body: &str,
    name: &str,
) -> Option<Vec<String>> {
    let sites = call_sites(body, name, true);
    // Every mention must be such a call: a path not called in place
    // (`let f = Size::add;`, `.map(Size::add)`) or a nested `fn name` may
    // still run a same-named function.
    let masked = mask_comments_and_strings(body);
    let bare = name.strip_prefix("r#").unwrap_or(name);
    let mentions = masked
        .match_indices(bare)
        .filter(|(start, _)| {
            !ident_char_before(&masked, *start) && !ident_char_at(&masked, start + bare.len())
        })
        .count();
    if mentions != sites.len() {
        return None;
    }
    sites
        .into_iter()
        .map(|(qualifier, is_method)| match qualifier {
            Some(mut segments) if !is_method => segments.pop(),
            _ => None,
        })
        .collect()
}

/// [`call_sites`] with each site's byte offset of the name in `body`.
fn call_site_offsets(
    body: &str,
    name: &str,
    with_methods: bool,
) -> Vec<(Option<Vec<String>>, bool, usize)> {
    let masked = mask_comments_and_strings(body);
    let name = name.strip_prefix("r#").unwrap_or(name);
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
        // `r#render(..)` calls `render` (#14087).
        let head = without_raw_prefix(&masked[..start]).trim_end();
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

/// Whether `masked[..name_start]` is a `fn` or `fn r#` declaration of `plain`.
fn fn_declares_name(masked: &str, name_start: usize, _plain: &str) -> bool {
    let head = masked[..name_start].trim_end();
    if head_word(head) == "fn" {
        return true;
    }
    if head.ends_with("r#") {
        let before_raw = head.trim_end_matches("r#").trim_end();
        return head_word(before_raw) == "fn";
    }
    false
}

/// Count `fn <name>` declarations in masked source (`fn r#name` counts too).
pub(in crate::analysis) fn free_fn_declarations_in_masked(masked: &str, name: &str) -> usize {
    let plain = unraw_identifier(name);
    masked
        .match_indices(plain)
        .filter(|&(at, _)| {
            !ident_char_before(masked, at)
                && !ident_char_at(masked, at + plain.len())
                && fn_declares_name(masked, at, plain)
        })
        .count()
}

/// `fn <name>` declarations spelled only inside `macro_rules!` bodies.
pub(in crate::analysis) fn free_fn_declarations_in_macro_bodies(source: &str, name: &str) -> usize {
    if !source.contains("macro_rules") {
        return 0;
    }
    use crate::analysis::probes::macro_definitions;
    let masked = mask_comments_and_strings(source);
    macro_definitions(source)
        .iter()
        .map(|def| {
            masked
                .get(def.start_byte..def.end_byte)
                .map(|body| free_fn_declarations_in_masked(body, name))
                .unwrap_or(0)
        })
        .sum()
}

/// Whether the test's file defines a rival `fn <owner name>` (any scope).
fn test_file_defines_fn(index: &RustIndex, test: &TestSummary, owner: &FunctionSummary) -> bool {
    index.files().get(&test.file).is_none_or(|facts| {
        let masked = mask_comments_and_strings(&facts.source);
        let defs = free_fn_declarations_in_masked(&masked, &owner.name);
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
        .any(|(qualifier, is_method)| site_calls_owner(index, owner, test, qualifier, is_method))
}

/// #19638: whether `text` spells at least one call of the owner's name and
/// every such call settles on the owner under [`text_calls_owner`]'s rules.
/// A line that also calls a same-named rival (`C::check(50) && check(10)`)
/// is refused: the single-site argument readers cannot tell which call's
/// arguments they read. Method syntax never reaches an associated function
/// without a `self` receiver, so a method site counts only for an owner that
/// takes one.
pub(in crate::analysis) fn text_calls_only_owner(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
    text: &str,
) -> bool {
    let sites = call_sites(text, &owner.name, true);
    !sites.is_empty()
        && sites.into_iter().all(|(qualifier, is_method)| {
            (!is_method || owner.item.has_self_param)
                && site_calls_owner(index, owner, test, qualifier, is_method)
        })
}

/// One call site of [`text_calls_owner`].
fn site_calls_owner(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
    qualifier: Option<Vec<String>>,
    is_method: bool,
) -> bool {
    let settles = match &qualifier {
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
                                anchored_rest(index, owner, test, module).is_some_and(|rest| {
                                    rest == &path[..]
                                        || module_reexports_self_type(
                                            index, owner, &path, rest, self_type,
                                        )
                                        || sibling_forward::sibling_method_forwards_to_owner(
                                            index, owner, rest, self_type,
                                        )
                                })
                            }))
                }
                _ => false,
            }
        }
        Some(segments) => qualified_call_names_owner(index, owner, test, segments),
    };
    if !settles {
        return false;
    }
    spelled_inherent_owner::inherent_spelled_path_admits_owner(
        index, owner, test, &qualifier, is_method,
    )
}

/// The scopes around `test`, read once per file: where its `use` items and
/// local names are.
fn test_name_scopes(index: &RustIndex, test: &TestSummary) -> Option<Arc<NameScopes>> {
    if let Some(scopes) = index.proptest_name_scopes(test) {
        return Some(scopes);
    }
    // A doc example's scopes are its own synthetic crate's, not those of
    // the file that holds the comment (#19478).
    if let Some(source) = index.doctest_source(test) {
        return crate::analysis::syntax::name_scopes_for_fn(
            source,
            test.start_line,
            crate::analysis::facts::DOCTEST_FUNCTION_NAME,
        )
        .map(Arc::new);
    }
    index
        .source_syntax
        .get(index, &test.file)?
        .name_scopes(test)
}

/// Whether every call of the owner's name in `test` is `Alias::name(..)`
/// through a renaming import `use <path>::<Type> as Alias;` whose spelled-out
/// call `<path>::<Type>::name(..)` settles on `owner` (#19634). Positive
/// evidence only: it substitutes the alias by its import path and asks the
/// reader that settles the spelled path ([`anchored_rest`] against
/// [`module_path_of`]), so an alias is credited exactly when the spelling
/// would be. It is read for a plain `pub` inherent associated function that
/// takes no `self` (a private or restricted one may be invisible at the
/// call, where a trait's same-named function wins), declared directly in an
/// `impl` that names its type without a path (`impl crate::model::C` sits
/// away from its type's module) and is a module-level item, with no `cfg` or
/// `cfg_attr` on the `fn`, the `impl`, an enclosing inline module or the
/// file ([`owner_impl_is_ungated_module_item`]: an impl compiled out of the
/// caller's build or nested in a function body or a `const` block is not
/// read), in a file whose module chain up to the crate root is unique and
/// carries no `cfg`/`cfg_attr` ([`owner_module_chain_is_ungated`]). A test
/// that also calls the name any other way (a bare call, a method call,
/// another path) is not read: that call may be the one an assertion pins.
/// Every macro call in the test must be an allow-listed std macro named by a
/// bare path whose tokens hold no `use`, item keyword or other nested macro
/// call, every attribute inside the test body must be a lint level
/// ([`test_macro_calls_are_inert`]), and no allow-listed macro name may be
/// rebound where the test calls it ([`inert_macro_names_may_be_rebound`]):
/// a macro's expansion may rebind the alias out of the scope reader's sight.
///
/// The alias must be bound once in the scopes around the test and by nothing
/// else ([`unambiguous_type_aliases`]: a second binding, a local item,
/// module, `let` or generic of its name, a block-scoped binding, a nested
/// function's import, a `cfg`-gated import, a glob and a leading `::` all
/// withhold it), its import must carry no attribute, and the path must start
/// at a crate name no module of the test file rebinds. A test file that may
/// splice items (a macro definition, an item-position macro, `include!`) or
/// remaps a module with `#[path]` is not read.
pub(in crate::analysis) fn renamed_type_call_names_owner(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
) -> bool {
    let FunctionContainer::Inherent { self_ty } = &owner.item.container else {
        return false;
    };
    // An impl that names its type by a path (`impl crate::model::C` in
    // `api`) does not sit in its type's module, so the module of the impl
    // is not the module a spelled path settles on (#19762 review).
    let head = self_ty
        .split_once('<')
        .map_or(&self_ty[..], |(head, _)| head);
    if owner.item.has_self_param || head.contains("::") {
        return false;
    }
    let FunctionImplContext::Impl { self_type } = &owner.impl_context else {
        return false;
    };
    // A private or restricted owner may be invisible at the call, and a
    // gated or nested impl may be compiled out or sit away from its module;
    // a trait's same-named function in scope then wins (#19762 review).
    if !super::transitive_reach::indexed_declaration(index, owner).is_some_and(|declaration| {
        use ra_ap_syntax::{AstNode, ast::HasVisibility};
        declaration
            .visibility()
            .is_some_and(|visibility| visibility.syntax().text() == "pub")
            && owner_impl_is_ungated_module_item(&declaration)
    }) || !owner_module_chain_is_ungated(index, &owner.file)
    {
        return false;
    }
    let Some(facts) = index.files().get(&test.file) else {
        return false;
    };
    let source: &str = &facts.source;
    // The scopes do not see into a macro's expansion, which may import or
    // declare the alias anew (#19762 review).
    if !test_macro_calls_are_inert(&test.body)
        || source_may_splice_items(source, true)
        || has_path_attribute(source)
        || package_remaps_owner_module_paths(index, owner)
    {
        return false;
    }
    let Some(owner_module) = module_path_of(owner, true) else {
        return false;
    };
    // A twin impl of the same type in the same module of the owner's crate
    // (`impl C<u8>` beside `impl C<u16>`) is not told apart by the path.
    if index.functions().iter().any(|other| {
        other.id != owner.id
            && other.name == owner.name
            // An integration-test file is a crate of its own.
            && !under_tests_dir(&other.file)
            && matches!(&other.impl_context,
                FunctionImplContext::Impl { self_type: own } if own == self_type)
            && module_path_of(other, true).is_none_or(|path| path == owner_module)
    }) {
        return false;
    }
    // A nested function in the test keeps the earlier reading: an assertion
    // inside one is not credited by a direct call, so settling the call would
    // only take away the reading the test had. A turbofish call is not read
    // by the spelled path either.
    if !test.nested_fn_names.is_empty() || name_takes_turbofish(&test.body, &owner.name) {
        return false;
    }
    // Every call of the owner's name in the test must be such an alias call:
    // a bare call, a method call or a differently spelled path may be the
    // call an assertion pins, and the alias call would lend it the credit.
    let sites = call_sites(&test.body, &owner.name, true);
    let mut used: Vec<&str> = Vec::new();
    for (qualifier, is_method) in &sites {
        match qualifier.as_deref() {
            Some([alias]) if !*is_method => used.push(alias.as_str()),
            _ => return false,
        }
    }
    if used.is_empty() {
        return false;
    }
    let Some(scopes) = test_name_scopes(index, test) else {
        return false;
    };
    // Only the aliases the test's calls use are read, and the file is parsed
    // once for all of them.
    let candidates: Vec<_> =
        crate::analysis::syntax::renamed_import::unambiguous_type_aliases(&scopes)
            .into_iter()
            .filter(|alias| used.contains(&alias.bound.as_str()))
            .collect();
    if candidates.is_empty() {
        return false;
    }
    let Some(attributed) = attributed_use_items(source) else {
        return false;
    };
    let settled: Vec<String> = candidates
        .into_iter()
        .filter(|alias| {
            let Some((ty, module)) = alias.path.split_last() else {
                return false;
            };
            let Some(first) = module.first() else {
                return false;
            };
            ty == self_type
                // A module the test file declares under the crate's name
                // is the rival the spelled path would name instead.
                && !mentions_word(source, &format!("mod {first}"))
                && !attributed
                    .iter()
                    .any(|item| mentions_word(item, &alias.bound))
                // A doc example's `crate::` names the example's own crate,
                // not the library (#19478).
                && !(first == "crate" && index.doctest_source(test).is_some())
                && anchored_rest(index, owner, test, module) == Some(&owner_module[..])
                && !inert_macro_names_may_be_rebound(index, owner, test, first)
        })
        .map(|alias| alias.bound)
        .collect();
    used.iter()
        .all(|alias| settled.iter().any(|name| name == alias))
}

/// (owner package, test package, alias crate name) of
/// [`inert_macro_names_may_be_rebound`]'s memoized package scan.
type InertMacroRebindingKey = (Option<String>, Option<String>, String);

/// The std macros a test may call around an alias call: each expands to an
/// expression or a statement that declares nothing into the caller's scope.
const INERT_STD_MACROS: [&str; 20] = [
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "dbg",
    "eprint",
    "eprintln",
    "format",
    "matches",
    "panic",
    "print",
    "println",
    "todo",
    "unimplemented",
    "unreachable",
    "vec",
    "write",
    "writeln",
];

/// Whether every macro call in the test `body` is one of
/// [`INERT_STD_MACROS`] named by a bare single-segment path, whose tokens hold
/// no `use` or item keyword and no nested call of another macro, and the body
/// holds no attribute but a lint level (#19762 review; the attributes on the
/// test `fn` itself are not part of the body). A scope reader does not see
/// into a macro's expansion, where `demo::rebind!();` or a block in a
/// macro argument may import or declare the alias anew. Read from the syntax
/// tree, so `dbg /* c */ !(..)` and `assert_eq\n!(..)` are macro calls too;
/// a body that does not parse is not read.
fn test_macro_calls_are_inert(body: &str) -> bool {
    use ra_ap_syntax::{AstNode, SyntaxKind, ast};
    const ITEM_WORDS: [&str; 14] = [
        "use",
        "struct",
        "enum",
        "union",
        "type",
        "trait",
        "mod",
        "impl",
        "fn",
        "extern",
        "macro_rules",
        "macro",
        "static",
        "const",
    ];
    const LINT_LEVELS: [&str; 5] = ["allow", "expect", "warn", "deny", "forbid"];
    let wrapped = format!("fn __ripr_test_body() {{\n{body}\n}}\n");
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(&wrapped) else {
        return false;
    };
    let tree = parse.tree();
    let single_segment = |path: Option<ast::Path>, allowed: &[&str]| {
        path.is_some_and(|path| {
            let text = path.syntax().to_string();
            allowed.contains(&text.as_str())
        })
    };
    // An attribute macro or a derive may emit items as well.
    if !tree
        .syntax()
        .descendants()
        .filter_map(ast::Attr::cast)
        .all(|attr| single_segment(attr.path(), &LINT_LEVELS))
    {
        return false;
    }
    // A macro defined in the body (a doc example keeps its `macro_rules!`)
    // may declare the alias, or shadow an allow-listed name, when expanded.
    // A precaution: other test files with a macro definition are refused by
    // `source_may_splice_items` before this reads them.
    if tree
        .syntax()
        .descendants()
        .any(|node| ast::MacroRules::can_cast(node.kind()) || ast::MacroDef::can_cast(node.kind()))
    {
        return false;
    }
    tree.syntax()
        .descendants()
        .filter_map(ast::MacroCall::cast)
        .all(|call| {
            if !single_segment(call.path(), &INERT_STD_MACROS) {
                return false;
            }
            let Some(tokens) = call.token_tree() else {
                return false;
            };
            let tokens: Vec<_> = tokens
                .syntax()
                .descendants_with_tokens()
                .filter_map(|element| element.into_token())
                .filter(|token| !token.kind().is_trivia())
                .collect();
            tokens.iter().enumerate().all(|(at, token)| {
                if ITEM_WORDS.contains(&token.text()) {
                    return false;
                }
                // `name ! (..)` among the tokens is a nested macro call.
                let nested = token.text() == "!"
                    && tokens
                        .get(at + 1)
                        .is_some_and(|next| matches!(next.text(), "(" | "[" | "{"))
                    && at
                        .checked_sub(1)
                        .and_then(|before| tokens.get(before))
                        .is_some_and(|before| before.kind() == SyntaxKind::IDENT);
                !nested
                    || at
                        .checked_sub(1)
                        .and_then(|before| tokens.get(before))
                        .is_some_and(|name| INERT_STD_MACROS.contains(&name.text()))
                        && at
                            .checked_sub(2)
                            .and_then(|before| tokens.get(before))
                            .is_none_or(|before| !matches!(before.text(), ":" | "::"))
            })
        })
}

/// Whether an [`INERT_STD_MACROS`] name may be bound to another macro where
/// the test calls it: a macro definition of that name, an import binding it,
/// a `#[macro_use]` (or otherwise attributed) `extern crate`, or a glob import
/// from a crate other than `std`/`core`/`alloc`, the crate itself
/// (`self`/`super`/`crate`) or `crate_name` (the alias's crate, whose files
/// are read here) in the test's file or in any non-integration-test file of
/// the owner's or the test's package. A macro called in item position there
/// (it may expand to such a definition) also answers yes. So do an
/// unparseable file and one with a `cfg` spelled as a raw identifier
/// (`#[r#cfg(..)]`, which the cfg readers of the owner's impl and module
/// chain do not see).
fn inert_macro_names_may_be_rebound(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
    crate_name: &str,
) -> bool {
    let owner_package = package_key_in(index, &owner.file);
    let test_package = package_key_in(index, &test.file);
    // The package scan does not depend on the test, so it is read once per
    // (packages, crate name); the test's own file is read for each test.
    let key = (owner_package, test_package, crate_name.to_string());
    file_may_rebind_inert_macro_name(index, &test.file, crate_name)
        || *index
            .call_identity_memos
            .inert_macro_rebinding
            .get_or_build(&key, || {
                let packages = [key.0.clone(), key.1.clone()];
                index.files().iter().any(|(path, _)| {
                    !under_tests_dir(path)
                        && packages.contains(&package_key_in(index, path))
                        && file_may_rebind_inert_macro_name(index, path, crate_name)
                })
            })
}

/// [`inert_macro_names_may_be_rebound`] for one indexed file.
fn file_may_rebind_inert_macro_name(index: &RustIndex, path: &Path, crate_name: &str) -> bool {
    use ra_ap_syntax::ast::{HasAttrs, HasName};
    use ra_ap_syntax::{AstNode, ast};
    let inert = |name: &str| INERT_STD_MACROS.contains(&name.trim_start_matches("r#"));
    let Some(tree) = index
        .source_syntax
        .get(index, path)
        .and_then(|snapshot| snapshot.tree())
    else {
        return true;
    };
    tree.syntax().descendants().any(|node| {
        // A `cfg` spelled so it does not parse as a cfg meta (`#[r#cfg(..)]`,
        // `#[r#cfg_attr(..)]`) still gates its item, but the cfg readers of
        // the owner's impl and module chain look for the cfg meta, so its
        // package is not read at all.
        if let Some(attr) = ast::Attr::cast(node.clone()) {
            return !matches!(
                attr.meta(),
                Some(ast::Meta::CfgMeta(_) | ast::Meta::CfgAttrMeta(_))
            ) && attr
                .path()
                .and_then(|path| path.segment())
                .is_some_and(|segment| {
                    matches!(
                        segment.syntax().to_string().trim_start_matches("r#"),
                        "cfg" | "cfg_attr"
                    )
                });
        }
        // A macro called in item position may expand to a macro definition
        // of an allow-listed name (`install_dbg!();` defining `dbg!`), whose
        // textual scope reaches later modules.
        if ast::MacroCall::can_cast(node.kind())
            && node.parent().is_some_and(|parent| {
                ast::SourceFile::can_cast(parent.kind())
                    || ast::ItemList::can_cast(parent.kind())
                    || ast::MacroItems::can_cast(parent.kind())
            })
        {
            return true;
        }
        if let Some(rules) = ast::MacroRules::cast(node.clone()) {
            return rules.name().is_none_or(|name| inert(name.text()));
        }
        if let Some(def) = ast::MacroDef::cast(node.clone()) {
            return def.name().is_none_or(|name| inert(name.text()));
        }
        if let Some(item) = ast::ExternCrate::cast(node.clone()) {
            return item.attrs().next().is_some();
        }
        let Some(tree) = ast::UseTree::cast(node) else {
            return false;
        };
        if tree.use_tree_list().is_some() {
            return false;
        }
        if tree.star_token().is_some() {
            // The first segment of the outermost path above the glob.
            let mut outer: Vec<ast::UseTree> = tree
                .syntax()
                .ancestors()
                .filter_map(ast::UseTree::cast)
                .collect();
            outer.reverse();
            let first = outer
                .iter()
                .find_map(ast::UseTree::path)
                .and_then(|path| path.first_segment())
                .map(|segment| segment.syntax().to_string());
            return first.is_none_or(|first| {
                !["std", "core", "alloc", "self", "super", "crate", crate_name]
                    .contains(&first.as_str())
            });
        }
        // The name a leaf binds: its rename, or its last segment (`self`
        // in a group binds the group's prefix, read by its text).
        if let Some(rename) = tree.rename() {
            return rename.name().is_some_and(|name| inert(name.text()));
        }
        tree.path()
            .and_then(|path| path.segment())
            .is_none_or(|segment| {
                let text = segment.syntax().to_string();
                if text == "self" {
                    let item = tree
                        .syntax()
                        .ancestors()
                        .find_map(ast::Use::cast)
                        .map(|item| item.syntax().to_string())
                        .unwrap_or_default();
                    INERT_STD_MACROS
                        .iter()
                        .any(|name| mentions_word(&item, name))
                } else {
                    inert(&text)
                }
            })
    })
}

/// Whether the owner's file is composed into its package's library by a
/// unique, ungated chain of module declarations from `src/lib.rs` (#19762
/// review): every `mod x;` or inline `mod x { .. }` on the way is the only
/// module of its name in its parent and carries no `cfg`/`cfg_attr` (outer or
/// inner), no `#[path]` remaps it, and no file the walk loads on the way
/// carries an inner `cfg`/`cfg_attr`. Two `mod api` alternatives under
/// opposite `cfg`s, a gated `mod outer { pub mod api; }`, a custom `[lib]`
/// root, a binary module or a chain that cannot be followed answer no, so a
/// build that compiles a mock `api` in place of the owner's file is not read.
fn owner_module_chain_is_ungated(index: &RustIndex, file: &Path) -> bool {
    *index
        .call_identity_memos
        .owner_module_chains
        .get_or_build(&file.to_path_buf(), || {
            if mounted_flat_bin(index, file).is_some()
                || !matches!(
                    custom_lib_root_reading(index, file),
                    CustomRootReading::NotBelowRoot
                )
            {
                return false;
            }
            declaration_chain_reaches_file_from_root(
                index,
                file,
                &super::owner_pin::target_root(file, index, &BTreeSet::new())
                    .unwrap_or_else(|| PathBuf::from("src/lib.rs")),
            )
        })
}

/// Whether the owner `fn` sits directly in an `impl` that is a module-level
/// item, with no `cfg` or `cfg_attr` on the `fn`, its `impl`, any enclosing
/// inline module in its file or the file's inner attributes (#19762 review);
/// the declarations above the file, up to the crate root, are read by
/// [`owner_module_chain_is_ungated`]. An impl that
/// a build compiles out (`#[cfg(test)]` is off for an integration test) or
/// that sits in a function body or a `const _` block is not read: the call
/// may then run a trait's same-named function instead.
fn owner_impl_is_ungated_module_item(declaration: &ra_ap_syntax::ast::Fn) -> bool {
    use ra_ap_syntax::ast::HasAttrs;
    use ra_ap_syntax::{AstNode, ast};
    // Inner attributes (`impl C { #![cfg(..)] .. }`, a `fn` body's
    // `#![cfg(..)]`, an inline `mod`'s) gate the item as much as outer ones.
    fn ungated(item: &dyn HasAttrs) -> bool {
        ast::attrs_including_inner(item).all(|attr| {
            attr.path()
                .and_then(|path| path.segment())
                .is_some_and(|segment| {
                    !matches!(
                        segment.syntax().to_string().trim_start_matches("r#"),
                        "cfg" | "cfg_attr"
                    )
                })
        })
    }
    if !ungated(declaration) {
        return false;
    }
    let Some(impl_item) = declaration
        .syntax()
        .parent()
        .filter(|parent| ast::AssocItemList::can_cast(parent.kind()))
        .and_then(|list| list.parent())
        .and_then(ast::Impl::cast)
    else {
        return false;
    };
    if !ungated(&impl_item) {
        return false;
    }
    let mut parent = impl_item.syntax().parent();
    loop {
        let Some(node) = parent else {
            return false;
        };
        if let Some(file) = ast::SourceFile::cast(node.clone()) {
            return ungated(&file);
        }
        let Some(module) = ast::ItemList::cast(node)
            .and_then(|list| list.syntax().parent())
            .and_then(ast::Module::cast)
        else {
            return false;
        };
        if !ungated(&module) {
            return false;
        }
        parent = module.syntax().parent();
    }
}

/// Whether `name` is followed by `::` anywhere in `body` (a turbofish call
/// such as `X::check::<u8>(..)` or `X::check :: <u8>(..)`, which the call
/// scanner does not read as a call site), with whitespace and comments
/// between them skipped.
fn name_takes_turbofish(body: &str, name: &str) -> bool {
    use ra_ap_syntax::{AstNode, SyntaxKind};
    let wrapped = format!("fn __ripr_test_body() {{\n{body}\n}}\n");
    // An unparseable body is read as taking one: the reading is withheld.
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(&wrapped) else {
        return true;
    };
    // Every token, inside macro token trees too, without trivia.
    let tokens: Vec<_> = parse
        .tree()
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .collect();
    tokens.iter().enumerate().any(|(at, token)| {
        let kind = |offset: usize| tokens.get(at + offset).map(|t| t.kind());
        token.kind() == SyntaxKind::IDENT
            && token.text().trim_start_matches("r#") == name
            && (kind(1) == Some(SyntaxKind::COLON2)
                || (kind(1) == Some(SyntaxKind::COLON) && kind(2) == Some(SyntaxKind::COLON)))
    })
}

/// The text of every `use` item of `source` that carries an attribute.
/// Unparseable source answers `None`.
fn attributed_use_items(source: &str) -> Option<Vec<String>> {
    use ra_ap_syntax::ast::HasAttrs;
    use ra_ap_syntax::{AstNode, ast};
    let parse = crate::analysis::syntax::parse_clean_source_file(source)?;
    Some(
        parse
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::Use::cast)
            .filter(|item| item.attrs().next().is_some())
            .map(|item| item.syntax().text().to_string())
            .collect(),
    )
}

/// #19641: whether every call of the owner's name in `test` is spelled
/// `path::Type::name(..)` with a module path that settles on another impl of
/// the same type name and method (`demo::b::C::check` beside an owner
/// `a::C::check`). Such a test never runs the owner, unless the other impl's
/// method only forwards its arguments to it (#19948). Only a path that
/// resolves to the module of a rival in the owner's own crate counts, so a
/// re-export, an unreadable or unanchored path, a package with a `#[path]`
/// remap, a bare `C::check`, a method call or any other spelling keeps the
/// relation.
pub(in crate::analysis) fn every_type_path_call_names_a_rival_impl(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
) -> bool {
    let FunctionImplContext::Impl { self_type } = &owner.impl_context else {
        return false;
    };
    let Some(owner_path) = module_path_of(owner, true) else {
        return false;
    };
    // A `#[path]` may mount a file away from the module path its layout
    // spells, so a rival's path is not established (#19760 review).
    if package_remaps_owner_module_paths(index, owner) {
        return false;
    }
    let owner_package = package_key_in(index, &owner.file);
    let layout = CrateLayout::new(index, owner_package.as_deref());
    let CrateClass::Crate(owner_crate) = layout.classify(index, &owner.file) else {
        return false;
    };
    // Only an impl in the owner's own crate shares its module paths; a
    // same-named module in another package or crate is no rival (#19760
    // review).
    let rival_paths: Vec<Vec<String>> = index
        .functions()
        .iter()
        .filter(|other| {
            other.name == owner.name
                && other.id != owner.id
                && matches!(&other.impl_context,
                    FunctionImplContext::Impl { self_type: own } if own == self_type)
                && package_key_in(index, &other.file) == owner_package
                && matches!(layout.classify(index, &other.file),
                    CrateClass::Crate(other_crate) if other_crate == owner_crate)
        })
        .filter_map(|other| module_path_of(other, true))
        .filter(|path| *path != owner_path)
        .collect();
    if rival_paths.is_empty() {
        return false;
    }
    let sites = call_sites(&test.body, &owner.name, true);
    !sites.is_empty()
        && sites.iter().all(|(qualifier, is_method)| {
            !is_method
                && qualifier.as_ref().is_some_and(|segments| {
                    let Some((last, module)) = segments.split_last() else {
                        return false;
                    };
                    last == self_type
                        && !module.is_empty()
                        && anchored_rest(index, owner, test, module).is_some_and(|rest| {
                            rival_paths
                                .iter()
                                .any(|path| *path == *module || *path == *rest)
                                && !sibling_forward::sibling_method_forwards_to_owner(
                                    index,
                                    owner,
                                    if rest.is_empty() { module } else { rest },
                                    self_type,
                                )
                        })
                })
        })
}

fn ufcs_module_path_names_rival_impl(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
    rival_paths: &[Vec<String>],
    self_type: &str,
    module: &[String],
) -> bool {
    if module.is_empty() {
        return false;
    }
    let rest = anchored_rest(index, owner, test, module);
    let matched_module = rival_paths.iter().any(|path| path.as_slice() == module);
    let matched_rest = rest
        .as_ref()
        .is_some_and(|rest| rival_paths.iter().any(|path| path.as_slice() == *rest));
    if !matched_module && !matched_rest {
        return false;
    }
    let forward_path: &[String] = match &rest {
        Some(rest) if matched_rest && !rest.is_empty() => &rest[..],
        _ => module,
    };
    !sibling_forward::sibling_method_forwards_to_owner(index, owner, forward_path, self_type)
}

fn ufcs_call_sites_name_a_rival_impl(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
    rival_paths: &[Vec<String>],
    self_type: &str,
    text: &str,
    name: &str,
) -> bool {
    let sites = call_sites(text, name, true);
    !sites.is_empty()
        && sites.into_iter().all(|(qualifier, is_method)| {
            !is_method
                && qualifier.as_ref().is_some_and(|segments| {
                    let Some((last, module)) = segments.split_last() else {
                        return false;
                    };
                    last == self_type
                        && ufcs_module_path_names_rival_impl(
                            index,
                            owner,
                            test,
                            rival_paths,
                            self_type,
                            module,
                        )
                })
        })
}

fn assertion_ufcs_path_calls_a_rival_impl(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
    assertion: &super::super::rust_index::OracleFact,
    rival_paths: &[Vec<String>],
    self_type: &str,
) -> bool {
    let body_lines: Vec<&str> = test.body.lines().collect();
    let name = &owner.name;
    let read_as = assertion
        .line
        .checked_sub(test.start_line + 1)
        .and_then(|offset| body_lines.get(offset))
        .copied()
        .unwrap_or(assertion.text.as_ref());
    let mut line_pins = ufcs_call_sites_name_a_rival_impl(
        index,
        owner,
        test,
        rival_paths,
        self_type,
        read_as,
        name,
    );
    for call in test
        .calls
        .iter()
        .filter(|call| call.line == assertion.line && call.name == *name)
    {
        let text = call.text.as_ref();
        if call_sites(text, name, true).is_empty() {
            continue;
        }
        if ufcs_call_sites_name_a_rival_impl(index, owner, test, rival_paths, self_type, text, name)
        {
            line_pins = true;
        } else {
            return false;
        }
    }
    line_pins
}

/// Whether some UFCS call of `name` in `text` names the owner through its
/// type-path qualifier (`demo::a::C::check`, `crate::r::C::check`, …).
fn type_path_call_in_text_names_owner(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
    text: &str,
    name: &str,
    self_type: &str,
) -> bool {
    call_sites(text, name, true)
        .into_iter()
        .any(|(qualifier, is_method)| {
            !is_method
                && qualifier.as_ref().is_some_and(|segments| {
                    segments.split_last().is_some_and(|(last, module)| {
                        last == self_type
                            && type_path_qualifier_names_owner(index, owner, test, module)
                    })
                })
        })
}

/// Whether `assertion` executes an inherent UFCS call that names the owner
/// type path (#22216; `demo::a::C::check` behind the crate name).
pub(in crate::analysis) fn assertion_observes_owner_type_path_call(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
    assertion: &super::super::rust_index::OracleFact,
    self_type: &str,
) -> bool {
    let body_lines: Vec<&str> = test.body.lines().collect();
    let name = &owner.name;
    let read_as = assertion
        .line
        .checked_sub(test.start_line + 1)
        .and_then(|offset| body_lines.get(offset))
        .copied()
        .unwrap_or(assertion.text.as_ref());
    if type_path_call_in_text_names_owner(index, owner, test, read_as, name, self_type) {
        return true;
    }
    test.calls
        .iter()
        .filter(|call| call.line == assertion.line && call.name == *name)
        .any(|call| {
            type_path_call_in_text_names_owner(
                index,
                owner,
                test,
                call.text.as_ref(),
                name,
                self_type,
            )
        })
}

/// Whether `assertion` checks a rival inherent method spelling, not the owner
/// (`let f = p::V::name; assert_eq!(f(..), ..)` or `assert_eq!(p::V::name(..), ..)`).
pub(in crate::analysis) fn assertion_settles_on_rival_inherent_method(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
    assertion: &super::super::rust_index::OracleFact,
) -> bool {
    if assertion_exercises_rival_function_item_binding(index, owner, test, assertion) {
        return true;
    }
    let FunctionImplContext::Impl { self_type } = &owner.impl_context else {
        return false;
    };
    let Some(rival_paths) = rival_impl_module_paths(index, owner, self_type) else {
        return false;
    };
    assertion_ufcs_path_calls_a_rival_impl(index, owner, test, assertion, &rival_paths, self_type)
}

/// Whether no assertion observes the owner but at least one assertion settles
/// on a rival UFCS path or rival function-item binding (#22216).
pub(in crate::analysis) fn assertions_settle_only_on_rival_impl(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
) -> bool {
    if super::related_tests::test_assertion_observes_inherent_owner(index, owner, test) {
        return false;
    }
    let FunctionImplContext::Impl { self_type } = &owner.impl_context else {
        return false;
    };
    if rival_impl_module_paths(index, owner, self_type).is_none() {
        let rival_binding = |assertion: &super::super::rust_index::OracleFact| {
            assertion_exercises_rival_function_item_binding(index, owner, test, assertion)
        };
        return test.assertions.iter().any(rival_binding)
            && test.assertions.iter().all(rival_binding);
    }
    test.assertions
        .iter()
        .any(|assertion| assertion_settles_on_rival_inherent_method(index, owner, test, assertion))
        && test.assertions.iter().all(|assertion| {
            assertion_settles_on_rival_inherent_method(index, owner, test, assertion)
        })
}

pub(in crate::analysis) fn simple_let_initializer_binding(line: &str) -> Option<(String, String)> {
    let rest = line.trim().strip_prefix("let ")?.trim();
    let rest = rest.strip_prefix("mut ").unwrap_or(rest);
    let (name_part, init) = rest.split_once('=')?;
    let name = name_part
        .split_whitespace()
        .next()
        .filter(|part| !part.is_empty())?
        .to_string();
    let init = init.trim().trim_end_matches(';').trim().to_string();
    (!init.is_empty()).then_some((name, init))
}

fn rival_impl_module_paths(
    index: &RustIndex,
    owner: &FunctionSummary,
    self_type: &str,
) -> Option<Vec<Vec<String>>> {
    let owner_path = module_path_of(owner, true)?;
    if package_remaps_owner_module_paths(index, owner) {
        return None;
    }
    let owner_package = package_key_in(index, &owner.file);
    let layout = CrateLayout::new(index, owner_package.as_deref());
    let CrateClass::Crate(owner_crate) = layout.classify(index, &owner.file) else {
        return None;
    };
    let rival_paths: Vec<Vec<String>> = index
        .functions()
        .iter()
        .filter(|other| {
            other.name == owner.name
                && other.id != owner.id
                && matches!(&other.impl_context,
                    FunctionImplContext::Impl { self_type: own } if own == self_type)
                && package_key_in(index, &other.file) == owner_package
                && matches!(layout.classify(index, &other.file),
                    CrateClass::Crate(other_crate) if other_crate == owner_crate)
        })
        .filter_map(|other| module_path_of(other, true))
        .filter(|path| *path != owner_path)
        .collect();
    (!rival_paths.is_empty()).then_some(rival_paths)
}

fn function_item_init_names_non_owner_method(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
    init: &str,
) -> bool {
    let name = &owner.name;
    let init = init
        .trim()
        .trim_end_matches(';')
        .trim()
        .trim_end_matches("()");
    let Some((type_path, method)) = init.rsplit_once("::") else {
        return false;
    };
    if method != name {
        return false;
    }
    if !type_path.contains("::") {
        return false;
    }
    let qualifier: Vec<String> = type_path
        .split("::")
        .filter(|segment| !segment.is_empty())
        .map(|segment| segment.to_string())
        .collect();
    if qualifier.is_empty() {
        return false;
    }
    let Some(ty) = super::related_tests::impl_self_type_name(&owner.id.0) else {
        return false;
    };
    let Some((type_segment, prefix)) = qualifier.split_last() else {
        return false;
    };
    if type_segment != &ty {
        return false;
    }
    if prefix.is_empty() {
        return false;
    }
    !type_path_qualifier_names_owner(index, owner, test, &qualifier)
}

fn assertion_text_invokes_binding(
    test: &TestSummary,
    assertion: &super::super::rust_index::OracleFact,
    read_as: &str,
    binding_name: &str,
) -> bool {
    let invokes = |text: &str| {
        super::related_tests::method_call_sites(text, binding_name)
            .next()
            .is_some()
            || text.contains(&format!("{binding_name}("))
    };
    invokes(read_as)
        || invokes(assertion.text.as_ref())
        || test
            .calls
            .iter()
            .any(|call| call.line == assertion.line && call.name == binding_name)
}

/// Whether `assertion` compares through a `let` binding whose initializer
/// names a rival UFCS path of the owner's inherent method (#22216).
pub(in crate::analysis) fn assertion_exercises_rival_function_item_binding(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
    assertion: &super::super::rust_index::OracleFact,
) -> bool {
    let FunctionImplContext::Impl { .. } = &owner.impl_context else {
        return false;
    };
    let body_lines: Vec<&str> = test.body.lines().collect();
    let read_as = assertion
        .line
        .checked_sub(test.start_line + 1)
        .and_then(|offset| body_lines.get(offset))
        .copied()
        .unwrap_or(assertion.text.as_ref());
    for line in body_lines.iter() {
        let Some((binding_name, init)) = simple_let_initializer_binding(line) else {
            continue;
        };
        let rival_init = function_item_init_names_non_owner_method(index, owner, test, &init);
        if !rival_init {
            continue;
        }
        if assertion_text_invokes_binding(test, assertion, read_as, &binding_name) {
            return true;
        }
    }
    false
}

fn production_call_context(caller: &FunctionSummary) -> TestSummary {
    TestSummary {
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
    }
}

/// Receipt attribution requires a bound call site. A production function
/// can call a same-named local closure without calling the ledger owner.
pub(in crate::analysis) fn gap_caller_reaches_owner(
    index: &RustIndex,
    owner: &FunctionSummary,
    caller: &FunctionSummary,
    calls: &super::TargetedCallSyntax<'_>,
) -> bool {
    let context = production_call_context(caller);
    if owner.item.has_self_param {
        return super::inherent_owner_call_resolves(&context, owner, index);
    }
    let syntax = &index.call_identity_memos.receiver_pin_syntax;
    calls
        .production_occurrences(
            &context,
            syntax.targeted_source_provenance_is_admitted(&context, index),
            |line, name| syntax.targeted_macro_binding_is_unambiguous(&context, line, name, index),
        )
        .iter()
        .filter(|call| call.name == owner.name && call.range.is_some())
        .any(|call| match (&call.shape, &owner.impl_context) {
            (super::TargetedCallShape::Bare, FunctionImplContext::Free) => {
                super::targeted_free_call_reaches_owner(&context, owner, None, index, syntax)
            }
            (
                super::TargetedCallShape::Path {
                    prefix,
                    generic: false,
                },
                FunctionImplContext::Impl { .. },
            ) => syntax.targeted_inherent_call_is_local(&context, owner, prefix, index),
            (
                super::TargetedCallShape::Path {
                    prefix,
                    generic: false,
                },
                FunctionImplContext::Free,
            ) => {
                let segments = prefix.split("::").map(str::to_owned).collect::<Vec<_>>();
                qualified_call_names_owner(index, owner, &context, &segments)
            }
            _ => false,
        })
}

/// Like [`text_calls_owner`], but resolves bare production calls through
/// [`OwnerCallIdentity`] instead of the test-specific rival heuristic (#6621).
pub(in crate::analysis) fn production_text_calls_owner(
    index: &RustIndex,
    owner: &FunctionSummary,
    caller: &FunctionSummary,
) -> bool {
    let test = production_call_context(caller);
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

/// The names under which the crate of `test_file` imports a second workspace
/// library whose root holds one plain `pub use owner_crate::..::name;`, so
/// `use facade::name;` in the test names the owner crate's type (#22730). Two
/// types of the name in the workspace give no answer: a longer path through
/// that library could name the other one.
pub(super) fn libraries_handing_on_type(
    index: &RustIndex,
    owner_root: &Path,
    test_file: &Path,
    name: &str,
) -> Vec<String> {
    if super::owner_pin::workspace_type_name_count(name, index) != 1 {
        return Vec::new();
    }
    let hands_on = |library: &PathBuf| {
        let Some(root) = index.files().get(library) else {
            return false;
        };
        let source = &root.data().source;
        library != owner_root
            && source.contains(name)
            && index
                .member_crates
                .library_dependency_name(library, owner_root)
                .and_then(|owner_as| root_reexports(source, &owner_as, name))
                .is_some_and(|exports| exports.item_module.is_some())
            && super::owner_pin::library_hands_on_one(index, library, name)
    };
    index
        .member_crates
        .library_root_files()
        .unwrap_or_default()
        .iter()
        .filter(|library| hands_on(library))
        .flat_map(|library| index.member_crates.import_names(test_file, library))
        .collect()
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
    // rustdoc compiles a doc example as its own crate that depends on the
    // library, so it names the library through its import names, though its
    // file is under `src/` (#19478). They are read from the manifest
    // snapshot that admitted the example, as its reach does
    // (`doctest_calls_free_owner`), not from the checkout's package names.
    if index.doctest_source(test).is_some() {
        return super::owner_pin::target_root(owner_file, index, &BTreeSet::new())
            .map(|owner_root| {
                index
                    .member_crates
                    .test_import_names(&test.file, &owner_root, true)
                    .into_iter()
                    .collect()
            })
            .unwrap_or_default();
    }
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
    // #19210: the one identity every consumer reads (rows, chain edges,
    // withheld declines), so a `#[path]`-loaded helper's call is settled by
    // the same predicate everywhere and never in one consumer alone.
    if loaded_test_helper_call_resolves(index, owner, test, call_text) {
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
    let quoted = stringify_ranges(&mask_comments_and_strings(body));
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
        let mut imports = scope
            .imports
            .iter()
            .filter(|import| import.bound == name)
            .peekable();
        if imports.peek().is_some() {
            // A `cfg`-gated import may be compiled out and leave the name to
            // an enclosing scope, so it settles nothing.
            return follow_use
                && imports.all(|import| match (&import.absolute_path, &import.binding) {
                    _ if import.conditional => false,
                    // `use ::pricing::discount;` starts in the extern
                    // prelude, which no scope here rebinds.
                    (Some(path), _) => {
                        path.len() > 1
                            && path.last().is_some_and(|last| last == name)
                            && extern_path_names_other_crate(&path[0], scopes, dependencies)
                    }
                    (None, UseBinding::Path(path)) => path.first().is_some_and(|first| {
                        path.len() > 1 && names_other_crate(first, scopes, dependencies, false)
                    }),
                    (None, UseBinding::Renamed(_) | UseBinding::Opaque) => false,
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
    crate_holds_no_indexed_function(name, dependencies)
}

/// Whether the crate the extern prelude names `name` holds no indexed
/// function: `std`, `core` or `alloc` while the manifest binds no crate of
/// that name, or a registry or git dependency nothing redirects (#16078).
fn crate_holds_no_indexed_function(
    name: &str,
    dependencies: &crate::analysis::facts::member_crates::ForeignDependencies,
) -> bool {
    (matches!(name, "std" | "core" | "alloc") && !dependencies.declared.contains(name))
        || dependencies.foreign.contains(name)
}

/// Whether `name`, the first segment after a leading `::`
/// (`::pricing::discount(..)`, `use ::pricing::discount;`), is a crate that
/// holds no indexed function (#16078). From edition 2018 such a path starts
/// in the extern prelude, which no local item, module, `use` or binding
/// enters, so a module of the test file named like the dependency does not
/// redirect it. An `extern crate .. as name;` can add `name` to that prelude,
/// so any import of `name` in scope fails open, as does edition 2015, where
/// `::` starts at the crate root.
fn extern_path_names_other_crate(
    name: &str,
    scopes: &NameScopes,
    dependencies: &crate::analysis::facts::member_crates::ForeignDependencies,
) -> bool {
    dependencies.extern_prelude_paths
        && !scopes
            .scopes
            .iter()
            .any(|scope| scope.imports_of(name).next().is_some())
        && crate_holds_no_indexed_function(name, dependencies)
}

/// The first segment of an extern-prelude path (`::pricing::discount`) that
/// ends `head`, the text before a call's name: `pricing`. A head that does
/// not end in such a path answers `None`, and so does a qualified-type head
/// (`<T as ::pricing::Price>::`) or a raw identifier segment.
fn extern_path_first_segment(head: &str) -> Option<&str> {
    let mut rest = head.trim_end();
    let mut first = None;
    while let Some(before) = rest.strip_suffix("::") {
        let before = before.trim_end();
        let word = head_word(before);
        if word.is_empty() {
            let opens_path = before
                .chars()
                .next_back()
                .is_none_or(|c| !matches!(c, '>' | '#' | ':'));
            return first.filter(|_| opens_path);
        }
        let ahead = &before[..before.len() - word.len()];
        if ahead.ends_with('#') {
            return None;
        }
        first = Some(word);
        rest = ahead.trim_end();
    }
    None
}

/// The first path segment of the `use` item that holds offset `at` of
/// `masked` (a body with comments and strings blanked), when `at` sits in
/// one: `pricing` for either name in `use pricing::{discount, tax};`, and
/// whether a leading `::` puts it in the extern prelude
/// (`use ::pricing::discount;`). A `use` that opens with a brace group has
/// no single first segment and answers `None`, as does an offset outside any
/// `use` item.
fn use_item_first_segment(masked: &str, at: usize) -> Option<(&str, bool)> {
    let before = &masked[..at];
    let keyword = before
        .rmatch_indices("use")
        .map(|(start, _)| start)
        .find(|start| {
            !ident_char_before(before, *start)
                && before[start + 3..].starts_with(char::is_whitespace)
        })?;
    // Attributes may sit before the keyword. A `cfg` or `cfg_attr` among
    // them makes the import conditional: with it compiled out, the name is
    // bound by whatever an enclosing scope imports, so the item settles
    // nothing and stays a mention.
    let mut lead = before[..keyword].trim_end();
    while lead.ends_with(']') {
        let attribute = lead.rfind("#[")?;
        if lead[attribute..].contains("cfg") {
            return None;
        }
        lead = lead[..attribute].trim_end();
    }
    // The keyword opens a statement, and only path text lies between it and
    // the offset, so the offset is inside this item and not a later one.
    let opens_statement = lead
        .chars()
        .next_back()
        .is_none_or(|c| matches!(c, ';' | '{' | '}'));
    let path = before[keyword + 3..].trim_start();
    let path_text_only = path.chars().all(|c| {
        c.is_alphanumeric() || c.is_whitespace() || matches!(c, '_' | ':' | '{' | '}' | ',' | '*')
    });
    if !opens_statement || !path_text_only {
        return None;
    }
    let (path, extern_prelude) = match path.strip_prefix("::") {
        Some(rest) => (rest.trim_start(), true),
        None => (path, false),
    };
    let end = path
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(path.len());
    (end > 0 && path[end..].trim_start().starts_with("::")).then(|| (&path[..end], extern_prelude))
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
    let quoted = stringify_ranges(&mask_comments_and_strings(body));
    let read: Vec<(Option<Vec<String>>, usize)> = call_site_offsets(body, &owner.name, false)
        .into_iter()
        .filter(|(_, _, at)| !quoted.iter().any(|range| range.contains(at)))
        .map(|(qualifier, _, at)| (qualifier, at))
        .collect();
    if read.is_empty() {
        return false;
    }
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
    // A mention of the name that is not one of the read call sites (a
    // function reference `let f = wscore::discount;`, a method call) may be
    // how the test runs the owner. The sites then do not speak for the
    // whole test, and it keeps the name-only reading. A `use` item whose
    // path starts at another crate (`use pricing::discount;`) is not such a
    // mention: it names that crate's item however it is then called.
    let masked = mask_comments_and_strings(body);
    let unread_mention = masked.match_indices(owner.name.as_str()).any(|(at, _)| {
        !ident_char_before(&masked, at)
            && !ident_char_at(&masked, at + owner.name.len())
            && !quoted.iter().any(|range| range.contains(&at))
            && !read.iter().any(|(_, site)| *site == at)
            && !use_item_first_segment(&masked, at).is_some_and(|(first, extern_prelude)| {
                if extern_prelude {
                    extern_path_names_other_crate(first, &scopes, &dependencies)
                } else {
                    names_other_crate(first, &scopes, &dependencies, false)
                }
            })
    });
    if unread_mention {
        return false;
    }
    read.iter().all(|(site, at)| match site.as_deref() {
        // An unread qualifier; a leading `::` path still names its crate.
        None => extern_path_first_segment(&masked[..*at])
            .is_some_and(|first| extern_path_names_other_crate(first, &scopes, &dependencies)),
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

/// Whether an item-position macro invocation in a scope a bare `name` can
/// see may emit or import an item of that name (#14087 shape C): the
/// function body, then the first module, then each module a `use super::*;`
/// reaches. The macro's expansion is not read, so the call may run the
/// macro's item and not the owner even with no other definition indexed; the
/// name-only admission of an unsettled call does not apply.
fn macro_may_bind_bare_name(scopes: &[Arc<NameScope>], name: &str) -> bool {
    let name = name.trim_start_matches("r#");
    for scope in scopes {
        if scope.macro_may_bind(name) {
            return true;
        }
        if scope.defines.contains(name) {
            return false;
        }
        if !scope.fn_body
            && !scope
                .globs
                .iter()
                .any(|glob| matches!(glob.as_deref(), Some([only]) if only == "super"))
        {
            return false;
        }
    }
    false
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
        let scope_chain: &[Arc<NameScope>] = scope
            .scopes
            .as_deref()
            .map_or(&[], |scopes| scopes.scopes.as_slice());
        match identity.target_of(&identity.resolve_spelled(&[], &scope)) {
            CallTarget::Owner => true,
            CallTarget::Other => false,
            CallTarget::Unsettled => {
                !macro_may_bind_bare_name(scope_chain, &owner.name)
                    && !name_bound_outside_owner_crate(index, owner, test)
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

/// Whether a test at the file root may call the owner through a single
/// body-local glob of the owner's dependency, despite a same-named
/// file-root function in the test file (#22064).
pub(in crate::analysis) fn test_body_glob_overrides_file_root_fn_rival(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
) -> bool {
    if test.file == owner.file || owner.item.container != FunctionContainer::Free {
        return false;
    }
    // Asked for every related test of every verdict, so each (test file,
    // owner name) pair is answered once per index, and that one answer reads
    // only the functions of that name from the index's by-name positions
    // instead of every function of the workspace.
    let owner_name = unraw_identifier(&owner.name);
    let key = format!("file-root-fn-rival:{:?}:{owner_name}", test.file);
    if !index.call_identity_memos.workspace_import_fact(&key, || {
        let functions = index.functions();
        index
            .call_identity_memos
            .function_positions_named(index, owner_name)
            .iter()
            .filter_map(|&position| functions.get(position))
            .any(|function| {
                function.item.container == FunctionContainer::Free
                    && function.item.has_body
                    && function.file == test.file
            })
    }) {
        return false;
    }
    let Some(facts) = index.files().get(&test.file) else {
        return false;
    };
    let modules = LocalModules::scan(
        facts.data().source.as_ref(),
        unraw_identifier(&owner.name),
        &test.name,
        test.start_line,
        &test.body,
    );
    modules.has_single_body_glob_at_file_root()
        && owner_or_solo_call_identity(index, owner).is_some_and(|identity| {
            identity.body_single_glob_narrows_to_owner_alone(test, index)
                && identity.resolve_call(test, index, &[]) == CallTarget::Owner
        })
}

/// Whether the owner's bare name is bound outside the owner's own crate in
/// `test`: an explicit import from a sibling, dependency or otherwise
/// unplaceable first segment, or a same-file definition in a file outside
/// the owner's crate. Such a binding names another function, so it never
/// lends owner rows (#9218) and withholds even alone. An unbound,
/// glob-bound or internally bound name (`crate`/`self`/`super`, the owner's
/// own crate identifiers inside that crate, or a local module) keeps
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
        && !test_body_glob_overrides_file_root_fn_rival(index, owner, test)
    {
        return true;
    }
    let in_owner_crate = scope.file_segments.is_some();
    let reexports = Arc::clone(&scope.crate_names.reexports);
    // Mirror `resolve_bare`: the nearest scope binding the name wins, and
    // only an explicit path it cannot place counts against admission.
    let names_own_crate = |first: &str| {
        own.iter()
            .any(|name| name == first || name.replace('-', "_") == first)
    };
    let Some((position, scope)) = scopes.scopes.iter().enumerate().find(|(_, scope)| {
        scope.imports.iter().any(|import| {
            import.bound == owner.name
                && (!matches!(import.binding, UseBinding::Opaque)
                    || import
                        .absolute_path
                        .as_ref()
                        .and_then(|p| p.first())
                        .is_some_and(|first| names_own_crate(first)))
        })
    }) else {
        return false;
    };
    let mut imports = scope
        .imports
        .iter()
        .filter(|import| import.bound == owner.name);
    imports.any(|import| {
        let binding = &import.binding;
        let path = match binding {
            UseBinding::Path(path) | UseBinding::Renamed(path) => path,
            UseBinding::Opaque => match &import.absolute_path {
                Some(path) => path,
                None => return false,
            },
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
            if matches!(first.as_str(), "crate" | "self" | "super") {
                return false;
            }
            let own_crate = names_own_crate(first);
            if own_crate && !in_owner_crate {
                if import.absolute_path.is_none()
                    && dependency_name_shadowed(&scopes.scopes[position..], first, &owner.name)
                {
                    return true;
                }
                // A module in the right crate can export a different function
                // under this spelling (#16561).
                let Some((item, module)) = path[1..].split_last() else {
                    return true;
                };
                let Some(owner_path) = identity.definitions.first().and_then(Option::as_deref)
                else {
                    return true;
                };
                return item != &owner.name
                    || !owner_crate.as_deref().is_some_and(|krate| {
                        module == owner_path
                            || module_reexports_owner(index, owner, owner_path, krate, module, true)
                    });
            }
            !own_crate && import.absolute_path.is_none()
        })
    })
}

/// Rust imports can see the enclosing module from a function body. Crossing
/// into a parent module requires an import there as well (`use super::*`).
fn dependency_name_shadowed(scopes: &[Arc<NameScope>], first: &str, imported: &str) -> bool {
    for scope in scopes {
        if scope.child_modules.contains(first)
            || (first != imported && crate_name_rebound(scope, first))
        {
            return true;
        }
        if !scope.fn_body
            && !scope
                .globs
                .iter()
                .flatten()
                .any(|path| path.as_slice() == ["super"])
        {
            break;
        }
    }
    false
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
pub(super) fn manifest_confirms_crate_root(index: &RustIndex, root: &Path) -> bool {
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

fn previous_line_ends_statement_boundary(prev: Option<&str>) -> bool {
    prev.is_none_or(|line| {
        let trimmed = line.trim_end();
        trimmed.ends_with(';') || trimmed.ends_with('{') || trimmed.ends_with('}')
    })
}

/// Whether `line` is only a free call to `name`, from the name through `);`.
fn line_is_only_owner_free_call_statement(line: &str, name: &str) -> bool {
    let trimmed = line.trim();
    let Some(body) = trimmed.strip_suffix(';') else {
        return false;
    };
    let body = body.trim();
    if body.contains(',') || body.contains("assert") {
        return false;
    }
    if body.contains('.') && !body.contains("::") {
        return false;
    }
    let sites = call_sites(body, name, true);
    !sites.is_empty() && sites.iter().all(|(_, is_method)| !*is_method)
}

/// Whether a resolved owner call on this line is discarded (`let _ = tag(1);`,
/// or a bare `tag(1);` whose previous line ends a statement or opens a block)
/// (#22216).
fn free_fn_owner_call_line_discards_value(line: &str, prev: Option<&str>, name: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.starts_with("let ") {
        let rest = trimmed.strip_prefix("let ").unwrap_or(trimmed).trim();
        let rest = rest.strip_prefix("mut ").unwrap_or(rest);
        let binding = rest
            .split('=')
            .next()
            .unwrap_or("")
            .split_whitespace()
            .next()
            .unwrap_or("");
        return binding == "_" && line.contains(name);
    }
    if trimmed.contains('=') {
        return false;
    }
    if line_is_only_owner_free_call_statement(line, name) {
        return previous_line_ends_statement_boundary(prev);
    }
    false
}

/// Whether the test retains the value of any production owner free call (so a
/// rival assertion must not demote the relation to token-only) (#22216).
fn free_fn_test_retains_any_owner_call_value(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
) -> bool {
    let Some(identity) = shared_owner_call_identity(index, owner) else {
        return false;
    };
    let name = &owner.name;
    let lines: Vec<&str> = test.body.lines().collect();
    lines.iter().enumerate().any(|(offset, line)| {
        if !line.contains(name) {
            return false;
        }
        let names_owner = call_sites(line, name, true)
            .into_iter()
            .any(|(qualifier, is_method)| {
                !is_method
                    && identity.resolve_call(test, index, qualifier.as_deref().unwrap_or_default())
                        == CallTarget::Owner
            });
        if !names_owner {
            return false;
        }
        let prev = offset.checked_sub(1).and_then(|i| lines.get(i)).copied();
        !free_fn_owner_call_line_discards_value(line, prev, name)
    })
}

/// Whether an assertion line's owner-name calls (including alias-expanded
/// facts) settle on the production owner (#22216 free-function form).
pub(in crate::analysis) fn test_assertion_observes_free_owner_call(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
) -> bool {
    let Some(identity) = shared_owner_call_identity(index, owner) else {
        return false;
    };
    let name = &owner.name;
    test.assertions.iter().any(|assertion| {
        test.calls
            .iter()
            .filter(|call| call.line == assertion.line && call.name == *name)
            .flat_map(|call| call_sites(&call.text, name, true))
            .any(|(qualifier, is_method)| {
                !is_method
                    && identity.resolve_call(test, index, qualifier.as_deref().unwrap_or_default())
                        == CallTarget::Owner
            })
    })
}

/// Rival assertion lines pin the test only when every production owner call
/// discards its value (`tag(1);`, `let _ = tag(1);`) and no assertion settles
/// on the owner (#22216).
pub(in crate::analysis) fn test_assertion_settles_only_on_rival_free_fn(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
) -> bool {
    if free_fn_test_retains_any_owner_call_value(index, owner, test)
        || test_assertion_observes_free_owner_call(index, owner, test)
    {
        return false;
    }
    let Some(identity) = shared_owner_call_identity(index, owner) else {
        return false;
    };
    let name = &owner.name;
    let mut pinned = false;
    for assertion in &test.assertions {
        let mut line_pins = false;
        for call in test
            .calls
            .iter()
            .filter(|call| call.line == assertion.line && call.name == *name)
        {
            let sites = call_sites(&call.text, name, true);
            if sites.is_empty() {
                continue;
            }
            if sites.iter().all(|(qualifier, is_method)| {
                !is_method
                    && identity.resolve_call(test, index, qualifier.as_deref().unwrap_or_default())
                        == CallTarget::Other
            }) {
                line_pins = true;
            } else {
                return false;
            }
        }
        if line_pins {
            pinned = true;
        }
    }
    pinned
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

/// Whether `test` spells `name` inside a macro whose definition is not settled
/// (#16277): it may call another function of that name, so the alias reading
/// (#14508) keeps the earlier relation.
pub(in crate::analysis) fn call_sits_in_an_unsettled_macro(
    index: &RustIndex,
    test: &TestSummary,
    name: &str,
) -> bool {
    use ra_ap_syntax::{AstNode, SyntaxKind, ast};
    let in_macro = |token: ra_ap_syntax::SyntaxToken| {
        token.kind() == SyntaxKind::IDENT
            && token.text() == name
            && token
                .parent_ancestors()
                .any(|node| ast::MacroCall::can_cast(node.kind()))
    };
    macro_scope_ancestors(index, test).is_none()
        && index
            .source_syntax
            .parse_fragment(&test.body)
            .is_none_or(|parse| {
                let mut elements = parse.tree().syntax().descendants_with_tokens();
                elements.any(|element| element.into_token().is_some_and(in_macro))
            })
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
    // hand-written twin does, `for gate in ..` included (#21380).
    let generated_body = match test.generated.as_ref() {
        None => None,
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
/// spells `name` where a binder may stand (after `let`, `mut`, `ref`, `for`, `fn`,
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
        let binder_head = matches!(head_word(head), "let" | "mut" | "ref" | "for")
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
                            .test_import_names(&test.file, &path.root, true)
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
pub(super) type UseLeaf = (Vec<String>, Option<String>, bool);

/// Walk parsed groups, inheriting the path and external marker only into
/// their own descendants. Sibling leaves cannot change each other's origin.
pub(super) fn expand_use_tree(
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
    allow_inline: bool,
) -> bool {
    let kind = if allow_inline {
        ExportKind::Function
    } else {
        ExportKind::Qualified
    };
    module_exports_item(
        index,
        owner,
        owner_path,
        owner_crate,
        module,
        allow_inline,
        (&owner.name, kind),
    )
}

/// #19763: whether `module` (anchored in the owner's crate, inline modules
/// included) re-exports the owner's self type `self_type` from the module
/// `owner_path` that holds the owner's `impl`, so `module::C::name(..)`
/// names the owner's own type (`pub mod r { pub use super::a::C; }`). The
/// rules are [`module_reexports_owner`]'s: a top-level `pub use` leaf, not
/// renamed, resolving to `owner_path::C`. A package with a `#[path]` remap
/// reads `false`.
pub(in crate::analysis) fn module_reexports_self_type(
    index: &RustIndex,
    owner: &FunctionSummary,
    owner_path: &[String],
    module: &[String],
    self_type: &str,
) -> bool {
    // A `#[path]` may mount a file away from the module path its layout
    // spells, so the file read as `module` may not be it (#19760 review).
    if package_remaps_owner_module_paths(index, owner) {
        return false;
    }
    let owner_package = package_key_in(index, &owner.file);
    let layout = CrateLayout::new(index, owner_package.as_deref());
    let CrateClass::Crate(owner_crate) = layout.classify(index, &owner.file) else {
        return false;
    };
    module_exports_item(
        index,
        owner,
        owner_path,
        &owner_crate,
        module,
        true,
        (self_type, ExportKind::Qualified),
    )
}

/// Shared reader of [`module_reexports_owner`] and
/// [`module_reexports_self_type`]: whether `module` re-exports
/// `owner_path::name` under `name`, read with `kind`'s binding rules.
fn module_exports_item(
    index: &RustIndex,
    owner: &FunctionSummary,
    owner_path: &[String],
    owner_crate: &str,
    module: &[String],
    allow_inline: bool,
    (name, kind): (&str, ExportKind),
) -> bool {
    use ra_ap_syntax::ast::{self, HasModuleItem, HasName};
    let owner_package = package_key_in(index, &owner.file);
    let layout = CrateLayout::new(index, owner_package.as_deref());
    index.files().iter().any(|(file, _)| {
        if package_key_in(index, file) != owner_package
            || under_tests_dir(file)
            || layout.class(index, file).as_deref() != Some(owner_crate)
        {
            return false;
        }
        let Some(file_module) = file_module_segments_in(index, file) else {
            return false;
        };
        let Some(inline) = module.strip_prefix(file_module.as_slice()) else {
            return false;
        };
        if !allow_inline && !inline.is_empty() {
            return false;
        }
        if allow_inline && file != &owner.file {
            // A tracked src/sub.rs can coexist with an inline mod sub. Only
            // files actually composed into the owner's target supply exports.
            let roots = BTreeSet::new();
            let Some(root) = super::owner_pin::target_root(file, index, &roots) else {
                return false;
            };
            if super::owner_pin::target_root(&owner.file, index, &roots) != Some(root)
                || index
                    .call_identity_memos
                    .receiver_pin_syntax
                    .file_cfg_gated(index, file)
            {
                return false;
            }
        }
        let Some(tree) = index
            .source_syntax
            .get(index, file)
            .and_then(|snapshot| snapshot.tree())
        else {
            return false;
        };
        let mut items: Vec<_> = tree.items().collect();
        for (offset, segment) in inline.iter().enumerate() {
            let mut modules = items.iter().filter_map(|item| match item {
                ast::Item::Module(module)
                    if module.name().is_some_and(|name| {
                        name.text().trim_start_matches("r#") == segment.trim_start_matches("r#")
                    }) =>
                {
                    Some(module)
                }
                _ => None,
            });
            let Some(module_item) = modules.next() else {
                // A public module alias may spell the owner's module. Match
                // its export against the owner's path and the remaining suffix.
                let Some(prefix) = owner_path.strip_suffix(&inline[offset + 1..]) else {
                    return false;
                };
                return exports_binding(
                    &items,
                    &module[..file_module.len() + offset],
                    segment,
                    prefix,
                    ExportKind::Module,
                );
            };
            if modules.next().is_some() || super::owner_pin::has_cfg_attr(module_item) {
                return false;
            }
            let Some(body) = module_item.item_list() else {
                return false;
            };
            items = body.items().collect();
        }
        let target = join(owner_path, &[name.to_string()]);
        exports_binding(&items, module, name, &target, kind)
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExportKind {
    Qualified,
    Function,
    Module,
}

/// Explicit bindings take precedence over globs. Every possible binding
/// must deliver the requested path before a direct import can claim it.
fn exports_binding(
    items: &[ra_ap_syntax::ast::Item],
    scope: &[String],
    export_name: &str,
    target: &[String],
    kind: ExportKind,
) -> bool {
    use ra_ap_syntax::ast::{HasName, HasVisibility};
    use ra_ap_syntax::{AstNode, ast};
    let direct_import = kind != ExportKind::Qualified;
    if direct_import
        && items.iter().any(|item| {
            matches!(item, ast::Item::MacroCall(_))
                || ast::AnyHasName::cast(item.syntax().clone())
                    .and_then(|named| named.name())
                    .is_some_and(|name| {
                        name.text().trim_start_matches("r#") == export_name.trim_start_matches("r#")
                    })
        })
    {
        return false;
    }
    let declared: BTreeSet<String> = items
        .iter()
        .filter_map(|item| match item {
            ast::Item::Module(module) => module
                .name()
                .map(|name| name.text().trim_start_matches("r#").to_string()),
            _ => None,
        })
        .collect();
    // Every top-level `pub use` leaf that binds the owner's name, or a
    // glob that might: explicit leaves beat globs, so the answer is the
    // explicit binding when there is one, else the globs together.
    let mut explicit = Vec::new();
    let mut globs = Vec::new();
    for item in items {
        let ast::Item::Use(use_item) = item else {
            continue;
        };
        let Some(use_tree) = use_item.use_tree() else {
            continue;
        };
        if !direct_import && use_item.visibility().is_none() {
            continue;
        }
        let mut leaves = Vec::new();
        expand_use_tree(&use_tree, &[], false, &mut leaves);
        for (mut path, alias, external) in leaves {
            if path.len() > 1 && path.last().is_some_and(|last| last == "self") {
                // A grouped self imports its prefix in the type namespace.
                if kind != ExportKind::Module {
                    continue;
                }
                path.pop();
            }
            let Some(last) = path.last() else { continue };
            let glob = last == "*";
            if !glob
                && alias.as_deref().unwrap_or(last).trim_start_matches("r#")
                    != export_name.trim_start_matches("r#")
            {
                continue;
            }
            if glob {
                path.pop();
                path.push(export_name.to_owned());
            }
            let resolved = match path.first().map(String::as_str) {
                Some("crate" | "self" | "super") => keyword_module(&path, scope),
                Some(first) if declared.contains(first.trim_start_matches("r#")) => {
                    Some(join(scope, &path))
                }
                _ => None,
            };
            let owns = resolved.as_ref().is_some_and(|resolved| {
                resolved
                    .iter()
                    .map(|name| name.trim_start_matches("r#"))
                    .eq(target.iter().map(|name| name.trim_start_matches("r#")))
            }) && (direct_import || alias.is_none())
                && !external
                && use_item.visibility().is_some()
                && !super::owner_pin::has_cfg_attr(use_item);
            if glob {
                globs.push(owns);
            } else {
                explicit.push(owns);
            }
        }
    }
    if explicit.is_empty() {
        !globs.is_empty() && globs.iter().all(|owns| *owns)
    } else {
        explicit.iter().all(|owns| *owns)
    }
}

/// Whether a type-path qualifier (`a::C`, `crate::r::C`, `h::V`, …) names
/// the owner's definition (#22216 UFCS disambiguation).
pub(in crate::analysis) fn type_path_qualifier_names_owner(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
    qualifier: &[String],
) -> bool {
    qualified_call_names_owner(index, owner, test, qualifier)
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
        // A doc example is another crate: `crate::` there names the example
        // itself, never the library (#19478).
        Some((first, rest)) if first == "crate" => (
            index.doctest_source(test).is_none()
                && package_key_in(index, &test.file) == owner_package
                && !under_tests_dir(&test.file)
                && !under_tests_dir(&owner.file)
                && layout.class(index, &test.file).as_deref() == Some(owner_crate.as_str()),
            rest,
        ),
        Some((first, rest)) => (
            names.contains(first)
                && !index.doctest_source(test).map_or_else(
                    || {
                        index.files().get(&test.file).is_some_and(|facts| {
                            mentions_word(&facts.data().source, &format!("mod {first}"))
                        })
                    },
                    |source| mentions_word(source, &format!("mod {first}")),
                ),
            rest,
        ),
        None => (false, qualifier),
    };
    anchored && module_reexports_owner(index, owner, &owner_path, &owner_crate, rest, false)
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
        scopes.scopes.iter().any(|scope| {
            scope.value_items.contains(&owner.name) || scope.block_value_bound.contains(&owner.name)
        })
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
/// would resolve to the local rival: grouped or chained `use` items and a
/// renamed bare import (shared call identity, #10240). A rival fn at the file
/// root counts from any module nested in the file (`use super::*`, `use
/// super::name`, `super::name(..)`). A bare call in the rival's own module is
/// withheld. A wrapper module that delegates to the library is
/// withheld too, because its call names the wrapper.
pub(in crate::analysis) fn test_calls_only_through_local_rival_module(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
) -> bool {
    if test.file == owner.file {
        return false;
    }
    // The reading withholds nothing unless the test's file defines a rival,
    // which is the case for few pairs: answer that before the key is built.
    if !index.call_identity_memos.free_fn_files.defines(
        index,
        &test.file,
        unraw_identifier(&owner.name),
    ) {
        return false;
    }
    #[cfg(test)]
    LOCAL_RIVAL_KEYED_ASKS.with(|asks| asks.set(asks.get() + 1));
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

#[cfg(test)]
thread_local! {
    static LOCAL_RIVAL_KEYED_ASKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many local-rival questions on this thread got as far as building a
/// memo key (test-only work count).
#[cfg(test)]
fn local_rival_keyed_asks() -> usize {
    LOCAL_RIVAL_KEYED_ASKS.with(std::cell::Cell::get)
}

fn local_rival_module_reading(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
) -> bool {
    // Before `LocalModules::scan`, which reads the whole test file (#22550).
    let defines_rival = index.functions().iter().any(|function| {
        function.file == test.file
            && unraw_identifier(&function.name) == unraw_identifier(&owner.name)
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
    let modules = LocalModules::scan(
        source,
        unraw_identifier(&owner.name),
        &test.name,
        test.start_line,
        &test.body,
    );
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
    /// The rivals in named modules declared `pub`. A glob reaches these from
    /// anywhere, and a private rival only from inside its own module.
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
        // A raw-spelled rival (`fn r#owner`) lexes as `r` then `owner` (#19605).
        let names_owner = |index: usize| {
            word_at(index) == Some(owner)
                || (word_at(index) == Some("r")
                    && word_at(index + 1) == Some(owner)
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
                LexToken::Word(word) if word == "fn" && names_owner(index + 1) => {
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
                        // The file root is the empty path. A glob reaches its
                        // private items from every module nested in the file,
                        // so only a rival in a named module needs `pub`.
                        if module.is_empty() {
                            found.rivals.insert(module);
                        } else {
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
                        // `use dep::{self, *};` may bring in the owner as
                        // `use dep::*;` does (#22064).
                        found.unreadable_owner_use |=
                            mentions_word(text, owner) || text.contains('*');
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

    /// Whether a glob import of `module` at the test brings a rival into
    /// scope: a public one, or a private one of a module the test is nested
    /// in, whose private items its descendants see (`use super::*`).
    fn glob_reaches_rival(&self, module: &[String]) -> bool {
        self.public_rivals.contains(module)
            || (self.rivals.contains(module) && self.scope.starts_with(module))
    }

    /// Whether the test body has exactly one glob `use` at the file-root test
    /// module (#22064 shape check only; export is settled separately).
    fn has_single_body_glob_at_file_root(&self) -> bool {
        !self.nested_blocked
            && self.scope.is_empty()
            && self.defining.contains(&Vec::new())
            && self.body_uses.len() == 1
            && self.body_uses[0].glob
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
                            .is_some_and(|module| self.glob_reaches_rival(&module))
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
                    .is_some_and(|module| self.glob_reaches_rival(&module))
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
            // `super::owner(..)`, `self::owner(..)` or, in an integration
            // crate, `crate::owner(..)` names the item of that module.
            return self.rivals.contains(&base);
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
    let name = name.strip_prefix("r#").unwrap_or(name);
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
        let head = without_raw_prefix(&masked[..start]).trim_end();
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
pub(in crate::analysis) fn cfg_predicate(predicate: &str) -> Option<bool> {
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

/// `text` without a raw-identifier prefix `r#` at its end: the text before
/// the identifier of `r#render`. Anything else is returned unchanged.
fn without_raw_prefix(text: &str) -> &str {
    match text.strip_suffix("r#") {
        Some(rest) if !rest.chars().next_back().is_some_and(is_ident_char) => rest,
        _ => text,
    }
}

/// The `a::b::` path segments ending `head`, outermost first.
fn qualifier_before(head: &str) -> Option<Vec<String>> {
    // A raw identifier (`b::r#render`, `r#b::render`) names the plain
    // identifier (#14087); any other `#` is not read, since it would
    // otherwise look like a boundary and turn the path into a bare call.
    let head = without_raw_prefix(head);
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
        let before_word =
            without_raw_prefix(before.get(..before.len() - word.len()).unwrap_or_default());
        if before_word.ends_with('#') {
            return None;
        }
        segments.push(word.to_string());
        rest = before_word.trim_end();
    }
    segments.reverse();
    Some(segments)
}

#[cfg(test)]
mod source_may_splice_tests;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod kept_reading_tests;
