//! Name-admitted dependent-package scope for Draft/Fast diff indexing (#5320).
//!
//! With unchanged tests, Draft/Fast selection indexes the changed packages
//! plus every package that reaches them through path dependencies (#2970
//! slice C). On a large workspace that reverse closure is most of the
//! repository: a two-file change in `bevy_reflect` selected 1,738 of 1,925
//! files and tripped the `diff_scope_oversized` guard. By default the
//! narrowing below runs only when that closure would exceed the narrowing
//! threshold (`RIPR_DIFF_NARROW_INDEX_FILES`, see
//! [`DependentScopeMode::Auto`]). That threshold bounds time; the separate,
//! higher `RIPR_MAX_DIFF_INDEX_FILES` guard bounds memory, so a narrowed
//! selection still over the threshold runs instead of refusing.
//!
//! The extra packages contribute few related tests here. The selection is
//! never workspace-complete, so the related-test package guard drops every
//! cross-package test that is not reached through the owner-uniqueness or
//! dependency-edge admits. Both admits require a workspace-complete index,
//! except the dependency-edge type-path route on an inherent-impl owner
//! whose whole package is indexed (#6617). What a dependent file can still
//! change is a whole-index scan:
//!
//! - name-keyed scans of the changed owner: the "may be reached unseen" and
//!   non-test-caller scans, same-named definitions (receiver identity,
//!   competing definitions), receiver type declarations, `impl <trait> for`
//!   receivers and the one-inherent-constructor count;
//! - a caller chain to the owner (the transitive and macro reach witnesses);
//! - a Cargo binary invocation (the subprocess reach limitation);
//! - module composition through `#[path]` and `include!` (file roles);
//! - a package nested under a changed one, which passes the package guard;
//! - a registered test-harness target;
//! - macro bindings that make `assert_eq!` and local empty macros ambiguous
//!   for the owner pin, unioned over every indexed file.
//!
//! [`AdmissionQuery`] evaluates the name-keyed scans over the changed
//! packages' own index first. Each is monotone in the files it sees, so a
//! scan those packages already decide needs no dependent file; only the
//! names left open become admission tests. Nested packages, harness targets
//! and composition or subprocess markers are admitted outright. The macro
//! bindings of withheld files are folded into the owner-pin unions without
//! indexing them. The witness walks run only for `no_static_path` findings
//! and `weakly_exposed` ones with only proximity evidence (#7071) or a weak
//! direct discriminator beside an unresolved macro route (#7542);
//! [`NarrowedScope::reach_index`] widens to the owner's caller levels on
//! demand, bounded by the walks' own depth, and names an unsearched reach
//! when that widening would exceed the narrowing threshold. Past
//! [`REACH_INDEX_CAPACITY`] distinct closures the scope builds one index over
//! the whole full selection and shares it (#9278).
//!
//! Every admission test is a lexical superset of the parser fact it stands
//! for: a call, definition or mention the index records is spelled in the
//! file's bytes. Two cases keep the full selection instead: a changed probe
//! file with no derivable package prefix (the related-test package guard does
//! not apply to it, so any indexed test may relate), and a selection that
//! already spans the workspace (narrowing would turn off the
//! workspace-complete admits).

use crate::analysis::cancellation;
use crate::analysis::classify;
use crate::analysis::consumed_source::ConsumedRustSources;
use crate::analysis::facts::{FunctionSummary, RustIndex};
use rayon::prelude::*;
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

/// Widened reach indexes retained at once. Owners alternate among a few
/// closures, so two slots remove the rebuilds while bounding the memory
/// the retained indexes hold (#5363; the 512 MB peak-RSS target stays).
pub(super) const REACH_INDEX_CAPACITY: usize = 2;

/// The cached value for `key`, built by `build` on a miss. `cache` holds at
/// most `capacity` entries, most recently used last, so a miss evicts the
/// stalest. A failed build leaves the cache unchanged.
fn most_recent_or_build<K: PartialEq, V>(
    cache: &mut Vec<(K, V)>,
    capacity: usize,
    key: K,
    build: impl FnOnce(&K) -> Result<V, String>,
) -> Result<&V, String> {
    if let Some(position) = cache.iter().position(|(cached, _)| *cached == key) {
        let entry = cache.remove(position);
        cache.push(entry);
    } else {
        let value = build(&key)?;
        if cache.len() >= capacity {
            cache.remove(0);
        }
        cache.push((key, value));
    }
    match cache.last() {
        Some((_, value)) => Ok(value),
        None => Err("reach index cache holds no entry after insertion; report this as a ripr bug with the command and workspace shape".to_string()),
    }
}

/// Dependent files read and scanned per parallel admission batch, bounding
/// how many withheld files' bytes are held at once.
const ADMISSION_BATCH_FILES: usize = 64;

/// Source bytes after which an admission batch stops reading, so a run of
/// large generated files holds at most this plus one file at once.
const ADMISSION_BATCH_BYTES: usize = 8 * 1024 * 1024;

/// Env override for the dependent scope. `auto` (also empty or unset)
/// admits by name only when the whole reverse closure would exceed the
/// narrowing threshold (`RIPR_DIFF_NARROW_INDEX_FILES`); `named` always
/// admits by name; `full` never does (the pre-#5320 selection). Anything else fails. `full` and `named` are the
/// operator escape hatches and the parity-check switches.
pub(crate) const DEPENDENT_SCOPE_ENV: &str = "RIPR_DIFF_DEPENDENT_SCOPE";

/// Which dependent-package selection a diff run uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DependentScopeMode {
    /// Admit dependent files by name when the full selection would exceed
    /// the narrowing threshold (the default). Under it the full selection
    /// already runs, and narrowing costs more than it saves whenever the
    /// witness closure ends up admitting most dependent files (measured on
    /// rust-analyzer: 17.0s narrowed against 14.0s full, identical output).
    Auto,
    /// Admit dependent files by name.
    NameAdmitted,
    /// Index every file of every dependent package.
    Full,
    /// Withhold every dependent file and never widen: the falsifying
    /// control that shows each admission rule is load-bearing.
    #[cfg(test)]
    CoreOnly,
}

impl DependentScopeMode {
    /// Whether a run whose full selection holds `selected` files, against a
    /// narrowing threshold of `limit`, narrows.
    pub(crate) fn narrows(self, selected: usize, limit: usize) -> bool {
        match self {
            Self::Auto => selected > limit,
            Self::NameAdmitted => true,
            Self::Full => false,
            #[cfg(test)]
            Self::CoreOnly => true,
        }
    }

    pub(crate) fn from_env() -> Result<Self, String> {
        #[cfg(test)]
        if let Some(mode) = FORCED_MODE.with(std::cell::Cell::get) {
            return Ok(mode);
        }
        Self::from_env_value(std::env::var(DEPENDENT_SCOPE_ENV))
    }

    fn from_env_value(value: Result<String, std::env::VarError>) -> Result<Self, String> {
        match value {
            Err(std::env::VarError::NotPresent) => Ok(Self::Auto),
            Err(std::env::VarError::NotUnicode(_)) => Err(format!(
                "{DEPENDENT_SCOPE_ENV} must be valid UTF-8; set it to `auto`, `named` or `full`, or unset it to use `auto`"
            )),
            Ok(raw) => match raw.trim() {
                "" | "auto" => Ok(Self::Auto),
                "named" => Ok(Self::NameAdmitted),
                "full" => Ok(Self::Full),
                other => Err(format!(
                    "{DEPENDENT_SCOPE_ENV} must be `auto`, `named` or `full`, got `{other}`; set one of those, or unset it to use `auto`"
                )),
            },
        }
    }
}

#[cfg(test)]
std::thread_local! {
    // Thread-owned so parallel tests never see each other's mode or files.
    static FORCED_MODE: std::cell::Cell<Option<DependentScopeMode>> =
        const { std::cell::Cell::new(None) };
    static FORCED_HARD_LIMIT: std::cell::Cell<Option<usize>> =
        const { std::cell::Cell::new(None) };
    static FORCED_REACH_LIMIT: std::cell::Cell<Option<usize>> =
        const { std::cell::Cell::new(None) };
    static OBSERVED_REACH_FILES: std::cell::RefCell<Vec<PathBuf>> =
        const { std::cell::RefCell::new(Vec::new()) };
    static OBSERVED_REACH_PARSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static OBSERVED_REACH_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static OBSERVED_MAIN_FILES: std::cell::RefCell<Option<Vec<PathBuf>>> =
        const { std::cell::RefCell::new(None) };
}

/// Run `work` with the dependent scope forced to `mode` on this thread.
#[cfg(test)]
pub(super) fn with_forced_mode<T>(mode: DependentScopeMode, work: impl FnOnce() -> T) -> T {
    FORCED_MODE.with(|forced| forced.set(Some(mode)));
    OBSERVED_REACH_FILES.with(|files| files.borrow_mut().clear());
    OBSERVED_REACH_PARSES.with(|parses| parses.set(0));
    OBSERVED_REACH_BUILDS.with(|builds| builds.set(0));
    OBSERVED_MAIN_FILES.with(|files| *files.borrow_mut() = None);
    let result = work();
    FORCED_MODE.with(|forced| forced.set(None));
    result
}

/// Run `work` with the reach-widening limit forced to `limit` on this
/// thread, so a small fixture can exercise the over-limit path.
#[cfg(test)]
pub(super) fn with_forced_reach_limit<T>(limit: usize, work: impl FnOnce() -> T) -> T {
    FORCED_REACH_LIMIT.with(|forced| forced.set(Some(limit)));
    let result = work();
    FORCED_REACH_LIMIT.with(|forced| forced.set(None));
    result
}

/// Run `work` with the hard index limit forced to `limit` on this thread,
/// so a small fixture can exercise the oversized shared-index path.
#[cfg(test)]
pub(super) fn with_forced_hard_limit<T>(limit: usize, work: impl FnOnce() -> T) -> T {
    FORCED_HARD_LIMIT.with(|forced| forced.set(Some(limit)));
    let result = work();
    FORCED_HARD_LIMIT.with(|forced| forced.set(None));
    result
}

/// The main-index files of the last narrowed run on this thread; `None`
/// when no run narrowed.
#[cfg(test)]
pub(super) fn observed_main_files() -> Option<Vec<PathBuf>> {
    OBSERVED_MAIN_FILES.with(|files| files.borrow().clone())
}

/// How many withheld files the reach closures on this thread parsed since
/// the last forced-mode run began.
#[cfg(test)]
pub(super) fn observed_reach_parses() -> usize {
    OBSERVED_REACH_PARSES.with(std::cell::Cell::get)
}

/// How many reach indexes (closure-specific or full-selection) this thread
/// built since the last forced-mode run began.
#[cfg(test)]
pub(super) fn observed_reach_builds() -> usize {
    OBSERVED_REACH_BUILDS.with(std::cell::Cell::get)
}

/// The withheld files the last reach widening on this thread admitted.
#[cfg(test)]
pub(super) fn observed_reach_files() -> Vec<PathBuf> {
    OBSERVED_REACH_FILES.with(|files| files.borrow().clone())
}

/// What a dependent file must spell to enter the main index. Each set
/// stands for one name-keyed scan the changed packages have not decided;
/// every such scan is monotone in the files it sees, so once the changed
/// packages decide it, more files cannot change it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct AdmissionQuery {
    /// Owners the "may be reached unseen" scan or the non-test-caller scan
    /// left open: any file spelling the name can decide them.
    mentioned: BTreeSet<String>,
    /// Owners with fewer than two indexed definitions of their name, or no
    /// competing definition for the return pin: another `fn <name>` can
    /// change receiver identity or the pin.
    defined: BTreeSet<String>,
    /// Receiver types no indexed `struct`/`enum`/`union` declares yet.
    declared_types: BTreeSet<String>,
    /// Traits whose default-method owners take receivers from every
    /// `impl <trait> for` block.
    implemented_traits: BTreeSet<String>,
    /// Receiver types whose one inherent constructor pins a test binding:
    /// another `impl <type>` block changes the count.
    impl_types: BTreeSet<String>,
    /// Self types of the `impl <trait> for` blocks seen so far for
    /// `implemented_traits`. Each is a default-method receiver once
    /// declared, and its inherent constructors pin bindings, so a file that
    /// declares one or opens an `impl` block for it joins the index.
    trait_receivers: BTreeSet<String>,
    /// Local empty-macro names the changed packages declare: a file that
    /// spells one can make that macro ambiguous for the owner pin.
    empty_macro_names: BTreeSet<String>,
    /// Changed packages' path prefixes. A package nested under one passes
    /// the related-test package guard, so its files relate like the
    /// owner's own.
    package_prefixes: BTreeSet<String>,
    /// A changed file is a binary root, so a dependent test that runs a
    /// Cargo binary is the subprocess-reach witness.
    binary_owner: bool,
    /// The workspace package names macro-binding scans treat as own.
    package_names: BTreeSet<String>,
}

impl AdmissionQuery {
    /// Evaluate the scans over the changed packages' own index for every
    /// function whose span holds a changed line. `changed_lines` holds
    /// new-side line numbers per changed probe file.
    pub(super) fn from_core_index(
        index: &RustIndex,
        changed_lines: &[(PathBuf, BTreeSet<usize>)],
    ) -> Self {
        let mut query = Self {
            package_names: index.package_names.clone(),
            ..Self::default()
        };
        // One workspace scan: `owner_may_be_reached_unseen` parses every
        // file that mentions `doc` and `!` (external doctest includes).
        // Calling it per changed-span owner re-parsed crates/ripr on every
        // doctor.rs / cli_smoke.rs function and hung PR evidence at 3600s.
        let unseen = classify::UnseenReachNames::build(index);
        // Each file's parse is independent and the answer is a name set, so
        // the scan fans out over the rayon pool; the union is order-free.
        let macro_sources: Vec<&str> = index
            .files()
            .values()
            .map(|facts| facts.data().source.as_ref())
            .filter(|source| source.contains("macro_rules"))
            .collect();
        query.empty_macro_names.extend(
            macro_sources
                .par_iter()
                .fold(BTreeSet::new, |mut acc, source| {
                    acc.extend(crate::analysis::syntax::local_empty_macro_names(source));
                    acc
                })
                .reduce(BTreeSet::new, |mut left, right| {
                    left.extend(right);
                    left
                }),
        );
        for (file, lines) in changed_lines {
            query
                .package_prefixes
                .extend(classify::package_prefix(file));
            query.binary_owner |= super::is_binary_source_path(file);
            for owner in index.functions().iter().filter(|function| {
                function.file == *file
                    && lines
                        .iter()
                        .any(|line| function.start_line <= *line && *line <= function.end_line)
            }) {
                query.insert_owner(owner, index, &unseen);
            }
        }
        for facts in index.files().values() {
            query.note_trait_receivers(&facts.source);
        }
        query
    }

    /// Record the self types `source` implements an owner's trait for.
    fn note_trait_receivers(&mut self, source: &str) {
        for trait_name in &self.implemented_traits {
            self.trait_receivers
                .extend(classify::trait_impl_self_type_names(source, trait_name));
        }
    }

    /// The admission test for files that declare or open an `impl` block
    /// for a trait receiver.
    fn trait_receiver_query(&self) -> Option<Self> {
        (!self.trait_receivers.is_empty()).then(|| Self {
            declared_types: self.trait_receivers.clone(),
            impl_types: self.trait_receivers.clone(),
            ..Self::default()
        })
    }

    fn insert_owner(
        &mut self,
        owner: &FunctionSummary,
        index: &RustIndex,
        unseen: &classify::UnseenReachNames,
    ) {
        // Probes name their owner by the id's last segment.
        let names = std::iter::once(owner.name.clone())
            .chain(owner.id.0.rsplit("::").next().map(str::to_string))
            .filter(|name| !name.is_empty())
            .collect::<BTreeSet<_>>();
        if !unseen.may_reach_unseen(owner) || classify::is_assertion_shaped_owner(owner, index) {
            self.mentioned.extend(names.iter().cloned());
        }
        // A dependent that names a function of an uncalled chain may enter it.
        if let Some(chain) = unseen.uncalled_chain(owner, index) {
            self.mentioned.extend(chain.names);
        }
        let same_named = index
            .functions()
            .iter()
            .filter(|function| function.name == owner.name)
            .count();
        let pin = classify::pin_scope_needs(owner, index);
        if same_named < 2 || pin.competing_definitions {
            self.defined.extend(names);
        }
        self.declared_types.extend(pin.receiver_type);
        self.implemented_traits.extend(pin.trait_impls);
        self.impl_types.extend(pin.constructor_type);
    }

    /// Whether `file` sits in a package nested under a changed package.
    fn nests_under_changed_package(&self, file: &Path) -> bool {
        let path = file.to_string_lossy().replace('\\', "/");
        let path = path.trim_start_matches("./");
        self.package_prefixes
            .iter()
            .any(|prefix| path.starts_with(prefix.as_str()))
    }

    /// Whether a dependent file with these bytes can change a scan the
    /// changed packages left open. Each test is a lexical superset of the
    /// parser fact the scan reads.
    fn admits(&self, bytes: &[u8]) -> bool {
        let tokens = identifier_runs(bytes).collect::<Vec<_>>();
        let spells = |names: &BTreeSet<String>| {
            !names.is_empty()
                && (tokens
                    .iter()
                    .any(|token| names.iter().any(|name| name.as_bytes() == *token))
                    || names
                        .iter()
                        .filter(|name| !name.is_ascii())
                        .any(|name| spells_at_ascii_boundary(bytes, name.as_bytes())))
        };
        let declares = |keywords: &[&[u8]], names: &BTreeSet<String>| {
            !names.is_empty()
                && tokens.windows(3).any(|window| {
                    keywords.contains(&window[0])
                        && names.iter().any(|name| {
                            let name = name.as_bytes();
                            // `fn r#match`: the raw prefix is its own token.
                            window[1] == name || (window[1] == b"r" && window[2] == name)
                        })
                })
                || tokens.last_chunk::<2>().is_some_and(|[keyword, name]| {
                    keywords.contains(keyword)
                        && names.iter().any(|known| known.as_bytes() == *name)
                })
        };
        spells(&self.mentioned)
            || (!self.mentioned.is_empty() && contains(bytes, b"include_str!"))
            || declares(&[b"fn"], &self.defined)
            || declares(
                &[b"struct", b"enum", b"union", b"trait", b"mod", b"type"],
                &self.declared_types,
            )
            || spells(&self.implemented_traits)
            || (self.binary_owner
                && (contains(bytes, b"CARGO_BIN_EXE_") || contains(bytes, b"cargo_bin")))
            || crate::analysis::workspace::composes_modules(bytes)
            || spells(&self.empty_macro_names)
            || (!self.impl_types.is_empty() && impl_header_names(bytes, &self.impl_types))
    }

    #[cfg(test)]
    pub(super) fn for_names(mentioned: &[&str], defined: &[&str]) -> Self {
        Self {
            mentioned: mentioned.iter().map(|name| (*name).to_string()).collect(),
            defined: defined.iter().map(|name| (*name).to_string()).collect(),
            ..Self::default()
        }
    }
}

/// The admission query for one diff run: the changed packages' index
/// (`core_files`, which holds every changed probe file) evaluated at the
/// changed lines. Reads are recorded in `consumed`. The built core index
/// is returned with the query (#8547): the main build reuses it instead
/// of decoding the fact cache and re-running post-processing a second
/// time over the same files.
pub(super) fn admission_query(
    root: &Path,
    core_files: &[PathBuf],
    changed_files: &[&crate::analysis::diff::ChangedFile],
    test_harnesses: &[crate::config::TestHarnessRegistration],
    consumed: &mut ConsumedRustSources,
) -> Result<(AdmissionQuery, crate::analysis::facts::CachedRustIndex), String> {
    let changed_lines = changed_files
        .iter()
        .map(|changed| {
            // A removed line contributes its new-side anchor and the line
            // above it: the deletion sits between the two.
            let lines =
                changed
                    .added_lines
                    .iter()
                    .map(|line| line.new_side_line)
                    .chain(changed.removed_lines.iter().flat_map(|line| {
                        [line.new_side_line.saturating_sub(1), line.new_side_line]
                    }))
                    .filter(|line| *line > 0)
                    .collect::<BTreeSet<_>>();
            (changed.path.clone(), lines)
        })
        .collect::<Vec<_>>();
    let cached = build_admission_core(root, core_files, test_harnesses, consumed)?;
    let query = AdmissionQuery::from_core_index(&cached.index, &changed_lines);
    Ok((query, cached))
}

/// The candidate file count includes the main index and module parents.
/// A file selected by name need not contain a real caller.
pub(super) fn apply_reach_search_over_limit(
    finding: &mut crate::domain::Finding,
    probe: &crate::domain::Probe,
    files: usize,
    limit: usize,
) {
    let owner = super::owner_name_from_id(&probe.owner, &probe.location.file)
        .unwrap_or_else(|| "the changed owner".to_string());
    finding.static_limit_kind = Some(crate::domain::StaticLimitKind::RustTransitiveReachUnresolved);
    finding
        .stop_reasons
        .push(crate::domain::StopReason::TransitiveReachUnresolved);
    finding.evidence.push(format!(
        "ripr did not search dependent packages in full for a test that reaches `{owner}`. \
         The search needs at least {files} Rust files including module context, \
         over the {limit}-file narrowing threshold. A test there \
         may still observe this change. Raise RIPR_DIFF_NARROW_INDEX_FILES to search them \
         (it is capped at RIPR_MAX_DIFF_INDEX_FILES)."
    ));
    finding.evidence.extend([
        format!(
            "{}changed owner `{owner}` in the main index",
            crate::domain::LIMITATION_LAST_ESTABLISHED_EDGE_PREFIX
        ),
        format!(
            "{}possible callers or tests beyond the {limit}-file narrowing threshold",
            crate::domain::LIMITATION_FIRST_UNRESOLVED_EDGE_PREFIX
        ),
        format!(
            "{}analysis/workspace/select",
            crate::domain::LIMITATION_ANALYZER_ROUTE_PREFIX
        ),
        format!(
            "{}the incomplete search cannot confirm or deny that a test observes the change",
            crate::domain::LIMITATION_NON_CLAIM_PREFIX
        ),
    ]);
}

/// The dependent files withheld from the main index, and the reach index
/// built from them on demand for the no-static-path witnesses.
pub(super) struct NarrowedScope {
    root: PathBuf,
    all_files: Vec<PathBuf>,
    main_files: Vec<PathBuf>,
    /// Dependent files not in the main index.
    withheld: Vec<PathBuf>,
    /// The identifiers each withheld file spells, read once at admission.
    tokens: WithheldTokens,
    /// Each searched owner's caller closure: the withheld files it admits,
    /// or where it passed the limit. The limit is fixed for the scope's
    /// run, so a cached `Over` stays valid.
    closures: std::collections::BTreeMap<String, Closure>,
    /// The most recently used widened indexes (at most
    /// [`REACH_INDEX_CAPACITY`], least recent first) and the files each
    /// holds; owners whose closure selects the same files reuse one.
    /// Owners alternate between a few closures, so a single slot rebuilt
    /// the same index repeatedly (#5363).
    reach_index: Vec<(Vec<PathBuf>, std::sync::Arc<RustIndex>)>,
    /// Closure-specific index builds so far (cache misses). Past
    /// [`REACH_INDEX_CAPACITY`] builds the run is alternating among more
    /// owners than the cache holds, and narrowing costs more than it saves
    /// (#9278).
    widened_builds: usize,
    /// The full selection exceeded the hard index limit, so the run keeps
    /// the bounded per-closure cache instead of indexing everything.
    full_declined: bool,
    /// One index over every selected file, built once the widened builds
    /// pass the cache capacity and then shared by all remaining owners.
    /// It holds a superset of each closure, and the witness walks are
    /// bounded by the closure, so verdicts match the per-closure index.
    full_reach: Option<std::sync::Arc<RustIndex>>,
    test_harnesses: Vec<crate::config::TestHarnessRegistration>,
    /// Bytes the reach widening read, for the run's consumed sources.
    consumed: ConsumedRustSources,
    /// `false` only for the test-only core-only control.
    widen: bool,
    /// The main index's files tokenized like [`Self::tokens`], built on the
    /// first closure search: every owner's seed scan reads the whole main
    /// index, and scanning it once per owner dominated large diffs (#8629).
    /// Like [`Self::closures`], it assumes one scope serves one main index,
    /// which its only caller holds borrowed for the scope's run; the file
    /// count is a cheap guard, not an identity.
    main_tokens: Option<MainTokens>,
    /// Call-name (bang trimmed) → caller-names map for the main index,
    /// built once on the first caller-level walk (#9212). Same one-scope,
    /// one-main-index assumption as [`Self::main_tokens`].
    main_callers: Option<CallersByCallee>,
}

/// [`WithheldTokens`] over the main index's files, with the file count it
/// was built from.
struct MainTokens {
    files: usize,
    tokens: WithheldTokens,
}

/// Which withheld files spell each identifier, and the `macro_rules!`
/// names each defines, so the reach closure never rereads a file. Ids are
/// positions in [`NarrowedScope::withheld`].
#[derive(Default)]
struct WithheldTokens {
    postings: std::collections::HashMap<Box<[u8]>, Vec<u32>>,
    /// Files with any non-ASCII byte. A non-ASCII name can sit at an ASCII
    /// word boundary the identifier runs do not split at (or inside a run
    /// they drop for its leading digit), so every one of these files may
    /// spell it.
    unicode: Vec<u32>,
    macros: Vec<Vec<String>>,
}

/// One withheld file's lexical facts, scanned off the main thread.
struct FileTokens {
    unicode: bool,
    unique: HashSet<Box<[u8]>>,
    macros: Vec<String>,
}

impl FileTokens {
    fn scan(bytes: &[u8]) -> Self {
        Self {
            unicode: !bytes.is_ascii(),
            unique: identifier_runs(bytes).map(Box::from).collect(),
            macros: macro_rules_names(bytes),
        }
    }
}

impl WithheldTokens {
    #[cfg(test)]
    fn insert(&mut self, id: u32, bytes: &[u8]) {
        self.insert_scanned(id, FileTokens::scan(bytes));
    }

    fn insert_scanned(&mut self, id: u32, file: FileTokens) {
        if file.unicode {
            self.unicode.push(id);
        }
        for token in file.unique {
            self.postings.entry(token).or_default().push(id);
        }
        self.macros.push(file.macros);
    }

    /// Ids of the files that may spell one of `names`, ascending.
    fn spelling(&self, names: &BTreeSet<String>) -> BTreeSet<u32> {
        let unicode = names.iter().any(|name| !name.is_ascii());
        names
            .iter()
            .filter_map(|name| self.postings.get(name.as_bytes()))
            .flatten()
            .chain(self.unicode.iter().filter(|_| unicode))
            .copied()
            .collect()
    }

    /// Keep only the ids `keep` maps, renumbered.
    fn retain(&mut self, keep: &[Option<u32>]) {
        for ids in self.postings.values_mut() {
            ids.retain_mut(|id| match keep.get(*id as usize).copied().flatten() {
                Some(new) => {
                    *id = new;
                    true
                }
                None => false,
            });
        }
        self.postings.retain(|_, ids| !ids.is_empty());
        self.unicode = self
            .unicode
            .iter()
            .filter_map(|id| keep.get(*id as usize).copied().flatten())
            .collect();
        let macros = std::mem::take(&mut self.macros);
        self.macros = macros
            .into_iter()
            .zip(keep)
            .filter(|(_, kept)| kept.is_some())
            .map(|(names, _)| names)
            .collect();
    }
}

/// The outcome of dependent admission for one diff run.
pub(super) struct DependentAdmission {
    /// The files the main index loads.
    pub(super) main_files: Vec<PathBuf>,
    /// `Some` when dependent files were withheld and the witness search must
    /// widen on demand.
    pub(super) narrowed: Option<NarrowedScope>,
    /// The withheld files' macro bindings, for the owner-pin unions.
    pub(super) withheld_macro_bindings: classify::WithheldMacroBindings,
}

/// Admit the dependent files of `full_files` that `query` can reach.
/// `core_files` is the selection without the dependent packages; it always
/// stays whole. Every withheld file is read once.
pub(super) fn admit_dependents(
    root: &Path,
    all_files: &[PathBuf],
    core_files: Vec<PathBuf>,
    full_files: &[PathBuf],
    query: &AdmissionQuery,
    test_harnesses: &[crate::config::TestHarnessRegistration],
    consumed: &mut ConsumedRustSources,
) -> Result<DependentAdmission, String> {
    let core = core_files.iter().cloned().collect::<BTreeSet<_>>();
    #[cfg(test)]
    let core_only = DependentScopeMode::from_env()? == DependentScopeMode::CoreOnly;
    #[cfg(not(test))]
    let core_only = false;
    let mut admitted = core_files;
    let mut withheld = Vec::new();
    let mut tokens = WithheldTokens::default();
    // The owner-pin unions span every indexed file; the withheld share is
    // folded in as each file is withheld, until one file may shadow any
    // name. A withheld file that module context later pulls back into the
    // main index then counts twice, which a union absorbs.
    let mut withheld_macro_bindings = classify::WithheldMacroBindings::default();
    let mut bindings_saturated = false;
    let mut withheld_routing_disabled = false;
    // File names spelled by `#[path]`/`include!` compositions, `"*"` for one
    // with no readable literal: a composed withheld binary's macros reach
    // the composing crate (#10191).
    let mut composition = ComposedTargets::default();
    composition.note_all(root, &admitted)?;
    let drop_ins = crate::analysis::facts::drop_in::DropInManifests::new(root);
    // #11613: a withheld file whose text a stored scan holds, and whose
    // recorded questions still get the recorded answers, is not parsed again
    // for its macro bindings.
    let stored_macro_scans = classify::WithheldMacroBindings::stored_scans(&drop_ins);
    let members = crate::analysis::facts::member_crates::MemberCrates::new(root);
    // A package nested under a changed one relates like the owner's own, so
    // it is read first: its local empty macros join the query.
    let mut query = query.clone();
    let (nested, dependent): (Vec<_>, Vec<_>) = full_files
        .iter()
        .filter(|file| !core.contains(*file))
        .partition(|file| !core_only && query.nests_under_changed_package(file));
    for file in nested {
        cancellation::checkpoint()?;
        let bytes = read_source(root, file)?;
        consumed.record(file, bytes.as_deref());
        if let Some(bytes) = bytes {
            let source = String::from_utf8_lossy(&bytes);
            if source.contains("macro_rules") {
                query
                    .empty_macro_names
                    .extend(crate::analysis::syntax::local_empty_macro_names(&source));
            }
            query.note_trait_receivers(&source);
            composition.note(file, &bytes);
            admitted.push(file.clone());
        }
    }
    // The admission test reads only fields the loop below never changes,
    // so each chunk's lexical scans run on the rayon workers; reads,
    // recording and every order-dependent fold stay sequential, in input
    // order.
    let token = cancellation::current_token();
    let mut next = 0;
    while next < dependent.len() {
        let mut loaded = Vec::with_capacity(ADMISSION_BATCH_FILES);
        let batch_start = next;
        let mut batch_bytes = 0usize;
        while next < dependent.len()
            && next - batch_start < ADMISSION_BATCH_FILES
            && batch_bytes < ADMISSION_BATCH_BYTES
        {
            let file = dependent[next];
            next += 1;
            cancellation::checkpoint()?;
            // The bytes decide admission, so they bind the result exactly as
            // an indexed file's bytes do.
            let bytes = read_source(root, file)?;
            consumed.record(file, bytes.as_deref());
            // No content to index: the full selection skips it too.
            if let Some(bytes) = bytes {
                batch_bytes = batch_bytes.saturating_add(bytes.len());
                loaded.push((file, bytes));
            }
        }
        type Scanned = (Option<ComposedReading>, Option<(FileTokens, bool)>);
        let scanned: Vec<Result<Scanned, String>> = loaded
            .par_iter()
            .map(|(file, bytes)| {
                cancellation::with_optional_token(token.as_ref(), || {
                    cancellation::checkpoint()?;
                    let composed = ComposedTargets::read(file, bytes);
                    let harness_target = test_harnesses
                        .iter()
                        .any(|registration| registration.target == **file);
                    let admit = !core_only && (harness_target || query.admits(bytes));
                    // The routing probe parses the file, so it runs here on
                    // the worker beside the token scan, not on the serial
                    // fold below.
                    let withheld = (!admit)
                        .then(|| crate::analysis::workspace::unparsed_source_may_mount(bytes))
                        // #23182: a file that does not parse may bind any macro
                        // for its own crate, which only the index can name.
                        .filter(|may_mount| core_only || *may_mount != Some(false))
                        .map(|may_mount| (FileTokens::scan(bytes), may_mount == Some(true)));
                    Ok((composed, withheld))
                })
            })
            .collect();
        for ((file, bytes), scan) in loaded.iter().zip(scanned) {
            cancellation::checkpoint()?;
            let (composed, scan) = scan?;
            composition.absorb(composed);
            match scan {
                None => {
                    if !query.implemented_traits.is_empty() {
                        query.note_trait_receivers(&String::from_utf8_lossy(bytes));
                    }
                    admitted.push((*file).clone());
                }
                Some((file_tokens, disables_routing)) => {
                    if disables_routing {
                        withheld_routing_disabled = true;
                    }
                    let id = u32::try_from(withheld.len()).map_err(|err| {
                        format!("dependent scope: too many withheld files: {err}")
                    })?;
                    tokens.insert_scanned(id, file_tokens);
                    withheld.push((*file).clone());
                    if !bindings_saturated {
                        // Read as the index does: a leading byte-order mark is
                        // not source, and left in place it made the whole file
                        // read as unparsed, refusing every trusted name.
                        bindings_saturated = withheld_macro_bindings.absorb_with_stored_scans(
                            file,
                            &crate::analysis::facts::rust_source_text(bytes).text,
                            &query.package_names,
                            &drop_ins,
                            &members,
                            stored_macro_scans.as_deref(),
                        );
                    }
                }
            }
        }
    }
    // A trait receiver's declaration or inherent constructor can sit in a
    // file that never spells the trait. Every file that implements the
    // trait spells it and is admitted above, so the receivers are complete
    // here and one pass over the withheld files that spell them suffices.
    if let Some(receivers) = query.trait_receiver_query().filter(|_| !core_only) {
        for id in tokens.spelling(&receivers.declared_types) {
            cancellation::checkpoint()?;
            let Some(file) = withheld.get(id as usize) else {
                continue;
            };
            if read_source(root, file)?.is_some_and(|bytes| receivers.admits(&bytes)) {
                admitted.push(file.clone());
            }
        }
    }
    if withheld_routing_disabled {
        withheld_macro_bindings.disable_crate_root_routing();
    }
    withheld_macro_bindings.widen_composed(&composition.binary_names);
    // A literal mount gives a withheld root another execution context. Index
    // the file itself so the full classifier sees its genuine parents. Only
    // files in this selection can enter, even if another root shares a name.
    if !core_only {
        admitted.extend(
            withheld_macro_bindings
                .confined_roots()
                .filter(|file| {
                    composition
                        .literal_modules
                        .contains(file.strip_prefix(".").unwrap_or(file))
                })
                .cloned(),
        );
    }
    admitted.sort();
    admitted.dedup();
    let main_files = crate::analysis::workspace::with_module_context_files(all_files, admitted);
    let main_set = main_files.iter().collect::<BTreeSet<_>>();
    let mut kept = 0u32;
    let keep = withheld
        .iter()
        .map(|file| {
            (!main_set.contains(file)).then(|| {
                kept += 1;
                kept - 1
            })
        })
        .collect::<Vec<_>>();
    withheld.retain(|file| !main_set.contains(file));
    tokens.retain(&keep);
    #[cfg(test)]
    OBSERVED_MAIN_FILES.with(|files| *files.borrow_mut() = Some(main_files.clone()));
    if withheld.is_empty() {
        return Ok(DependentAdmission {
            main_files,
            narrowed: None,
            withheld_macro_bindings,
        });
    }
    Ok(DependentAdmission {
        main_files: main_files.clone(),
        narrowed: Some(NarrowedScope {
            root: root.to_path_buf(),
            all_files: all_files.to_vec(),
            main_files,
            withheld,
            tokens,
            closures: std::collections::BTreeMap::new(),
            reach_index: Vec::new(),
            widened_builds: 0,
            full_declined: false,
            full_reach: None,
            test_harnesses: test_harnesses.to_vec(),
            consumed: ConsumedRustSources::default(),
            widen: !core_only,
            main_tokens: None,
            main_callers: None,
        }),
        withheld_macro_bindings,
    })
}

/// One caller level's admitted files, parsed (`None` when no withheld file
/// spells a name), and the `macro_rules!` names they define.
type LevelAdmission = (Option<RustIndex>, Vec<String>);

/// Call-name (bang trimmed) → names of functions and tests that call it.
type CallersByCallee = std::collections::HashMap<String, BTreeSet<String>>;

/// One admitted index plus the inverted caller map built as it is
/// admitted, so later levels look up instead of scanning it again (#9212).
struct IndexedCallers {
    index: RustIndex,
    callers: CallersByCallee,
}

impl IndexedCallers {
    fn from_index(index: RustIndex) -> Self {
        #[cfg(test)]
        CALLER_MAP_BUILDS.with(|builds| builds.set(builds.get() + 1));
        Self {
            callers: callers_by_callee(&index),
            index,
        }
    }
}

/// One owner's caller closure.
enum Closure {
    /// The withheld files the closure admits.
    Files(BTreeSet<PathBuf>),
    /// The last permitted level still added callers and files remain
    /// outside this search. Keep these files available for witnesses.
    DepthLimited(BTreeSet<PathBuf>),
    /// The closure stopped once the main files plus the files it had
    /// reached, with their module parents, exceeded the limit; at least
    /// this many files take part.
    Over(usize),
}

/// The witness index outcome for one owner.
pub(super) enum ReachIndex {
    /// The main index already holds every file the owner's reach can touch.
    Main,
    /// A wider index holding the owner's caller closure.
    Widened {
        index: std::sync::Arc<RustIndex>,
        files: Vec<PathBuf>,
    },
    /// The scope's one full-selection index ([`NarrowedScope::shared_reach`]).
    /// It carries no borrow so the caller can derive per-index lookups from
    /// it once and reuse them for every finding.
    Shared,
    /// The caller closure would exceed the index file limit; the witness
    /// search cannot run over every file that can take part in it.
    OverLimit { files: usize, limit: usize },
}

impl NarrowedScope {
    pub(super) fn depth_limited(&self, owner: &str) -> bool {
        matches!(self.closures.get(owner), Some(Closure::DepthLimited(_)))
    }

    /// The index the no-static-path witnesses must search for `owner`.
    ///
    /// Both witness walks run forward from a test's callee at most
    /// [`classify::MAX_TRANSITIVE_DEPTH`] hops, resolving every hop by bare
    /// name, and end at a call to the owner or at an invocation of a macro
    /// whose definition mentions it. So every function on a witness path
    /// sits within that many caller levels of those seeds, and every
    /// witnessing test spells a name on one of those levels. The closure
    /// admits, level by level, the withheld files that spell a seed or a
    /// caller name; a file on a path spells the name of its next hop, so it
    /// is admitted by the level below it.
    pub(super) fn reach_index(
        &mut self,
        owner: &str,
        main_index: &RustIndex,
        limit: usize,
        hard_limit: usize,
    ) -> Result<ReachIndex, String> {
        if !self.widen {
            return Ok(ReachIndex::Main);
        }
        #[cfg(test)]
        let hard_limit = FORCED_HARD_LIMIT
            .with(std::cell::Cell::get)
            .unwrap_or(hard_limit);
        #[cfg(test)]
        let limit = FORCED_REACH_LIMIT
            .with(std::cell::Cell::get)
            .unwrap_or(limit);
        if !self.closures.contains_key(owner) {
            let closure = self.extend_reach(owner, main_index, limit)?;
            self.closures.insert(owner.to_string(), closure);
            #[cfg(test)]
            OBSERVED_REACH_FILES.with(|files| {
                *files.borrow_mut() = self
                    .closures
                    .values()
                    .filter_map(|closure| match closure {
                        Closure::Files(files) | Closure::DepthLimited(files) => Some(files),
                        Closure::Over(_) => None,
                    })
                    .flatten()
                    .cloned()
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect();
            });
        }
        let closure = match self.closures.get(owner) {
            Some(Closure::Over(files)) => {
                return Ok(ReachIndex::OverLimit {
                    files: *files,
                    limit,
                });
            }
            Some(Closure::Files(files) | Closure::DepthLimited(files)) if !files.is_empty() => {
                files
            }
            _ => return Ok(ReachIndex::Main),
        };
        // This owner's closure only: another owner's wider closure must not
        // push this one over the limit, and the count includes the module
        // parents the widened index loads.
        let selected = self
            .main_files
            .iter()
            .cloned()
            .chain(closure.iter().cloned())
            .collect::<Vec<_>>();
        let files =
            crate::analysis::workspace::with_module_context_files(&self.all_files, selected);
        if files.len() > limit {
            return Ok(ReachIndex::OverLimit {
                files: files.len(),
                limit,
            });
        }
        let cached = self.reach_index.iter().any(|(held, _)| *held == files);
        if self.full_reach.is_none()
            && !self.full_declined
            && !cached
            && self.widened_builds >= REACH_INDEX_CAPACITY
        {
            let everything = self.full_selection_files();
            // The main index refuses a selection past the hard limit before
            // building it; narrowing may have admitted it only because it
            // shrank that selection, so the shared index must not exceed it.
            if everything.len() > hard_limit {
                self.full_declined = true;
            } else {
                #[cfg(test)]
                OBSERVED_REACH_BUILDS.with(|builds| builds.set(builds.get() + 1));
                let index = build_index(
                    &self.root,
                    &everything,
                    &self.test_harnesses,
                    &mut self.consumed,
                )?
                .index;
                self.reach_index.clear();
                self.full_reach = Some(std::sync::Arc::new(index));
            }
        }
        if self.full_reach.is_some() {
            return Ok(ReachIndex::Shared);
        }
        let consumed = &mut self.consumed;
        let builds = &mut self.widened_builds;
        let (root, harnesses) = (&self.root, &self.test_harnesses);
        let arc = most_recent_or_build(
            &mut self.reach_index,
            REACH_INDEX_CAPACITY,
            files.clone(),
            |files| {
                *builds += 1;
                #[cfg(test)]
                OBSERVED_REACH_BUILDS.with(|count| count.set(count.get() + 1));
                build_index(root, files, harnesses, consumed)
                    .map(|cached| std::sync::Arc::new(cached.index))
            },
        )?;
        Ok(ReachIndex::Widened {
            index: arc.clone(),
            files,
        })
    }

    /// The pre-#5320 selection: the main files and every withheld dependent,
    /// which is what `RIPR_DIFF_DEPENDENT_SCOPE=full` indexes.
    fn full_selection_files(&self) -> Vec<PathBuf> {
        let selected = self
            .main_files
            .iter()
            .chain(&self.withheld)
            .cloned()
            .collect::<Vec<_>>();
        crate::analysis::workspace::with_module_context_files(&self.all_files, selected)
    }

    /// The full-selection index once the run switched to it, else `None`.
    pub(super) fn shared_reach(&self) -> Option<std::sync::Arc<RustIndex>> {
        self.full_reach.clone()
    }

    /// The bytes the reach widening read.
    pub(super) fn into_consumed(self) -> ConsumedRustSources {
        self.consumed
    }

    /// The withheld files `owner`'s caller closure admits, or the count at
    /// which it passed `limit`. The count only grows level by level, and
    /// the module parents the widened index adds only add to it, so a
    /// closure stopped here would be over the limit at its end too.
    fn extend_reach(
        &mut self,
        owner: &str,
        main_index: &RustIndex,
        limit: usize,
    ) -> Result<Closure, String> {
        let mut admitted = Vec::new();
        let mut admitted_now = BTreeSet::new();
        let mut names = HashSet::from([owner.to_string()]);
        // Seeds: the owner, then every macro defined in a file that spells
        // it (a superset of the macros whose definition mentions it).
        let mut seed_macros = self.main_macros_spelling(owner, main_index)?;
        let Some((index, macros)) = self.admit_spelling(
            &BTreeSet::from([owner.to_string()]),
            &mut admitted_now,
            limit,
        )?
        else {
            return Ok(self.over(&admitted_now));
        };
        seed_macros.extend(macros);
        admitted.extend(index.map(IndexedCallers::from_index));
        seed_macros.retain(|name| !names.contains(name));
        let mut frontier = BTreeSet::new();
        if !seed_macros.is_empty() {
            names.extend(seed_macros.iter().cloned());
            let Some((index, _)) = self.admit_spelling(&seed_macros, &mut admitted_now, limit)?
            else {
                return Ok(self.over(&admitted_now));
            };
            admitted.extend(index.map(IndexedCallers::from_index));
            // Every invoker spells a seed macro, so it sits in the main
            // index or a file admitted just now: the first caller level.
            let seed_macro_bytes = byte_names(&seed_macros);
            frontier = std::iter::once(main_index)
                .chain(admitted.iter().map(|admitted| &admitted.index))
                .flat_map(|index| macro_body_callers(index, &seed_macro_bytes))
                .filter(|name| !names.contains(name))
                .collect::<BTreeSet<_>>();
        }
        if self.main_callers.is_none() {
            #[cfg(test)]
            CALLER_MAP_BUILDS.with(|builds| builds.set(builds.get() + 1));
            self.main_callers = Some(callers_by_callee(main_index));
        }
        for level in 0..classify::MAX_TRANSITIVE_DEPTH {
            cancellation::checkpoint()?;
            let main_callers = self.main_callers.as_ref().ok_or_else(|| {
                "dependent scope: main caller map missing after insert".to_string()
            })?;
            let callers = caller_names(main_callers, &names)
                .into_iter()
                .chain(
                    admitted
                        .iter()
                        .flat_map(|index| caller_names(&index.callers, &names)),
                )
                .filter(|name| !names.contains(name))
                .chain(if level == 0 {
                    std::mem::take(&mut frontier)
                } else {
                    BTreeSet::new()
                })
                .collect::<BTreeSet<_>>();
            if callers.is_empty() {
                return Ok(Closure::Files(admitted_now));
            }
            names.extend(callers.iter().cloned());
            let Some((index, _)) = self.admit_spelling(&callers, &mut admitted_now, limit)? else {
                return Ok(self.over(&admitted_now));
            };
            admitted.extend(index.map(IndexedCallers::from_index));
        }
        if admitted_now.len() < self.withheld.len() {
            Ok(Closure::DepthLimited(admitted_now))
        } else {
            Ok(Closure::Files(admitted_now))
        }
    }

    /// The `macro_rules!` names defined in main-index files that spell
    /// `owner` as a whole identifier.
    fn main_macros_spelling(
        &mut self,
        owner: &str,
        main_index: &RustIndex,
    ) -> Result<BTreeSet<String>, String> {
        let files = main_index.files();
        if self
            .main_tokens
            .as_ref()
            .is_none_or(|main| main.files != files.len())
        {
            #[cfg(test)]
            MAIN_TOKEN_BUILDS.with(|builds| builds.set(builds.get() + 1));
            let mut tokens = WithheldTokens::default();
            // Each file's token scan reads only its own bytes, so a batch is
            // scanned on the rayon workers and folded here in file order;
            // batching caps the scanned token sets alive at once at
            // ADMISSION_BATCH_FILES (a file count, not a byte bound).
            let sources = files.values().collect::<Vec<_>>();
            let token = cancellation::current_token();
            let mut id = 0usize;
            for batch in sources.chunks(ADMISSION_BATCH_FILES) {
                cancellation::checkpoint()?;
                let scanned: Vec<Result<FileTokens, String>> = batch
                    .par_iter()
                    .map(|facts| {
                        cancellation::with_optional_token(token.as_ref(), || {
                            cancellation::checkpoint()?;
                            Ok(FileTokens::scan(facts.source.as_bytes()))
                        })
                    })
                    .collect();
                for file_tokens in scanned {
                    let file_id = u32::try_from(id)
                        .map_err(|err| format!("dependent scope: too many main files: {err}"))?;
                    tokens.insert_scanned(file_id, file_tokens?);
                    id += 1;
                }
            }
            self.main_tokens = Some(MainTokens {
                files: files.len(),
                tokens,
            });
        }
        let Some(main) = self.main_tokens.as_ref() else {
            return Ok(BTreeSet::new());
        };
        // The postings are exact for an ASCII name; for a non-ASCII one they
        // are a superset, so confirm each candidate against its source.
        let owner_bytes = byte_names(&BTreeSet::from([owner.to_string()]));
        let sources = files.values().collect::<Vec<_>>();
        Ok(main
            .tokens
            .spelling(&BTreeSet::from([owner.to_string()]))
            .into_iter()
            .filter(|id| {
                owner.is_ascii()
                    || sources
                        .get(*id as usize)
                        .is_some_and(|facts| spells_any(facts.source.as_bytes(), &owner_bytes))
            })
            .filter_map(|id| main.tokens.macros.get(id as usize))
            .flatten()
            .cloned()
            .collect())
    }

    fn over(&self, reached: &BTreeSet<PathBuf>) -> Closure {
        Closure::Over(self.selected_count(reached.iter()))
    }

    /// Files the widened index would load for the main files plus
    /// `reached`, counting the module parents it adds (#5450).
    fn selected_count<'a>(&self, reached: impl Iterator<Item = &'a PathBuf>) -> usize {
        let selected = self
            .main_files
            .iter()
            .cloned()
            .chain(reached.cloned())
            .collect::<Vec<_>>();
        crate::analysis::workspace::with_module_context_files(&self.all_files, selected).len()
    }

    /// Index the withheld files not yet admitted that spell one of `names`,
    /// with the `macro_rules!` names they define. `None` when they would
    /// take the main files plus the closure, with the module parents the
    /// widened index loads, past `limit`: they are counted
    /// into `admitted_now` but never parsed (#5450).
    fn admit_spelling(
        &mut self,
        names: &BTreeSet<String>,
        admitted_now: &mut BTreeSet<PathBuf>,
        limit: usize,
    ) -> Result<Option<LevelAdmission>, String> {
        let mut new_files = Vec::new();
        let mut macros = Vec::new();
        for id in self.tokens.spelling(names) {
            let Some(file) = self.withheld.get(id as usize) else {
                continue;
            };
            // A file an earlier owner's closure admitted is parsed again
            // here (a cache hit): its callers belong to this closure too.
            if admitted_now.contains(file) {
                continue;
            }
            if let Some(defined) = self.tokens.macros.get(id as usize) {
                macros.extend(defined.iter().cloned());
            }
            new_files.push(file.clone());
        }
        if new_files.is_empty() {
            return Ok(Some((None, macros)));
        }
        if self.selected_count(admitted_now.iter().chain(&new_files)) > limit {
            admitted_now.extend(new_files);
            return Ok(None);
        }
        // The level scan reads only call and body facts, so the parse is
        // enough; the reach index runs the full role pipeline later.
        let index = parse_index(&self.root, &new_files, &mut self.consumed)?;
        #[cfg(test)]
        OBSERVED_REACH_PARSES.with(|parses| parses.set(parses.get() + new_files.len()));
        admitted_now.extend(new_files);
        Ok(Some((Some(index), macros)))
    }
}

/// Inverted call-name (bang trimmed) → caller-names map for one index.
fn callers_by_callee(index: &RustIndex) -> CallersByCallee {
    let mut callers = CallersByCallee::new();
    let mut record = |name: &str, calls: &[crate::analysis::facts::CallFact]| {
        for call in calls {
            callers
                .entry(call.name.trim_end_matches('!').to_string())
                .or_default()
                .insert(name.to_string());
        }
    };
    for function in index.functions() {
        record(&function.name, &function.calls);
    }
    for test in index.tests() {
        record(&test.name, &test.calls);
    }
    callers
}

/// Union of the caller-name sets for each name in `names`.
fn caller_names(callers: &CallersByCallee, names: &HashSet<String>) -> BTreeSet<String> {
    names
        .iter()
        .filter_map(|name| callers.get(name))
        .flatten()
        .cloned()
        .collect()
}

/// Scan-based caller names: the pre-#9212 `caller_names` body, kept as the
/// closure-equality oracle.
#[cfg(test)]
fn caller_names_by_scan(index: &RustIndex, names: &HashSet<String>) -> BTreeSet<String> {
    let calls_any = |calls: &[crate::analysis::facts::CallFact]| {
        calls
            .iter()
            .any(|call| names.contains(call.name.trim_end_matches('!')))
    };
    index
        .functions()
        .iter()
        .filter(|function| calls_any(&function.calls))
        .map(|function| function.name.clone())
        .chain(
            index
                .tests()
                .iter()
                .filter(|test| calls_any(&test.calls))
                .map(|test| test.name.clone()),
        )
        .collect()
}

/// Names of functions and tests in `index` whose body spells one of
/// `macros`: an invocation the call facts may not record.
fn macro_body_callers(index: &RustIndex, macros: &HashSet<Vec<u8>>) -> Vec<String> {
    if macros.is_empty() {
        return Vec::new();
    }
    index
        .functions()
        .iter()
        .filter(|function| spells_any(function.body.as_bytes(), macros))
        .map(|function| function.name.clone())
        .chain(
            index
                .tests()
                .iter()
                .filter(|test| spells_any(test.body.as_bytes(), macros))
                .map(|test| test.name.clone()),
        )
        .collect()
}

fn load(
    root: &Path,
    files: &[PathBuf],
    consumed: &mut ConsumedRustSources,
) -> Result<Vec<(PathBuf, Vec<u8>)>, String> {
    let mut loaded = Vec::with_capacity(files.len());
    for file in files {
        cancellation::checkpoint()?;
        let bytes = read_source(root, file)?;
        consumed.record(file, bytes.as_deref());
        if let Some(bytes) = bytes {
            loaded.push((file.clone(), bytes));
        }
    }
    Ok(loaded)
}

fn parse_index(
    root: &Path,
    files: &[PathBuf],
    consumed: &mut ConsumedRustSources,
) -> Result<RustIndex, String> {
    crate::analysis::facts::parse_loaded_files_with_cache(root, &load(root, files, consumed)?)
}

fn build_index(
    root: &Path,
    files: &[PathBuf],
    test_harnesses: &[crate::config::TestHarnessRegistration],
    consumed: &mut ConsumedRustSources,
) -> Result<crate::analysis::facts::CachedRustIndex, String> {
    let loaded = load(root, files, consumed)?;
    crate::analysis::rust_index::build_analysis_index_from_loaded_files(
        root,
        &loaded,
        test_harnesses,
    )
}

/// [`build_index`] for the admission core, the one index the main build
/// later extends: it keeps its parsed copy for that extension (#21723). The
/// reach indexes are read as built, so they do not pay for the copy.
fn build_admission_core(
    root: &Path,
    files: &[PathBuf],
    test_harnesses: &[crate::config::TestHarnessRegistration],
    consumed: &mut ConsumedRustSources,
) -> Result<crate::analysis::facts::CachedRustIndex, String> {
    let loaded = load(root, files, consumed)?;
    crate::analysis::rust_index::build_extensible_analysis_index_from_loaded_files(
        root,
        &loaded,
        test_harnesses,
    )
}

/// The same bytes the index loads: committed content for a committed-history
/// diff, the worktree otherwise.
fn read_source(root: &Path, file: &Path) -> Result<Option<Vec<u8>>, String> {
    crate::analysis::committed_source::read_source_bytes(root, file)
        .map_err(|err| format!("failed to read {}: {err}", root.join(file).display()))
}

fn byte_names(names: &BTreeSet<String>) -> HashSet<Vec<u8>> {
    names
        .iter()
        .filter(|name| !name.is_empty())
        .map(|name| name.as_bytes().to_vec())
        .collect()
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

/// Identifier-shaped byte runs. Non-ASCII bytes count as identifier bytes,
/// so a Unicode identifier stays one token and a match is never split. A
/// run with non-ASCII bytes also yields its ASCII parts: the whole-index
/// name scans take ASCII word boundaries, so `“owner”` in a doc comment
/// names `owner` for them and must spell it here too.
fn identifier_runs(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes
        .split(|byte| !is_identifier_byte(*byte))
        .flat_map(|run| {
            let unicode = !run.is_ascii();
            std::iter::once(run).chain(run.split(|byte| !byte.is_ascii()).filter(move |_| unicode))
        })
        .filter(|run| run.first().is_some_and(|first| !first.is_ascii_digit()))
}

/// Whether `bytes` spell any of `names` as a whole identifier, comments and
/// strings included (a superset of every parser fact). A non-ASCII name is
/// also matched at ASCII word boundaries, which the runs do not split at.
fn spells_any(bytes: &[u8], names: &HashSet<Vec<u8>>) -> bool {
    if names.is_empty() {
        return false;
    }
    if names.iter().all(|name| is_plain_ascii_identifier(name)) {
        return ascii_word_runs(bytes).any(|run| names.contains(run));
    }
    identifier_runs(bytes).any(|run| names.contains(run))
        || names
            .iter()
            .filter(|name| !name.is_ascii())
            .any(|name| spells_at_ascii_boundary(bytes, name))
}

/// A non-empty ASCII identifier that does not start with a digit.
fn is_plain_ascii_identifier(name: &[u8]) -> bool {
    name.first().is_some_and(|first| !first.is_ascii_digit())
        && name
            .iter()
            .all(|byte| *byte == b'_' || byte.is_ascii_alphanumeric())
}

/// Maximal runs of ASCII word bytes. For a plain ASCII name, being one of
/// these runs is the same as being one of [`identifier_runs`]: a run
/// bounded by non-identifier bytes, or the ASCII part of a Unicode run.
/// This is the hot loop of every reach-closure scan, so it skips the
/// Unicode bookkeeping.
fn ascii_word_runs(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes
        .split(|byte| !(*byte == b'_' || byte.is_ascii_alphanumeric()))
        .filter(|run| !run.is_empty())
}

#[cfg(test)]
fn spells_any_slow(bytes: &[u8], names: &HashSet<Vec<u8>>) -> bool {
    !names.is_empty()
        && (identifier_runs(bytes).any(|run| names.contains(run))
            || names
                .iter()
                .filter(|name| !name.is_ascii())
                .any(|name| spells_at_ascii_boundary(bytes, name)))
}

fn spells_at_ascii_boundary(bytes: &[u8], name: &[u8]) -> bool {
    let ascii_word = |byte: &u8| byte.is_ascii_alphanumeric() || *byte == b'_';
    let mut rest = bytes;
    while let Some(at) = find(rest, name) {
        let end = at + name.len();
        if !rest[..at].last().is_some_and(ascii_word)
            && !rest[end..].first().is_some_and(ascii_word)
        {
            return true;
        }
        rest = &rest[at + 1..];
    }
    false
}

/// Whether some `impl ... {` header in `bytes` spells one of `types` as a
/// whole identifier: a superset of every inherent `impl <type>` block.
fn impl_header_names(bytes: &[u8], types: &BTreeSet<String>) -> bool {
    let names = types
        .iter()
        .map(|name| name.as_bytes().to_vec())
        .collect::<HashSet<_>>();
    let mut rest = bytes;
    while let Some(at) = find(rest, b"impl") {
        let before_ok = at == 0 || !is_identifier_byte(rest[at - 1]);
        let after = &rest[at + b"impl".len()..];
        let after_ok = after.first().is_none_or(|byte| !is_identifier_byte(*byte));
        if before_ok && after_ok {
            let end = after
                .iter()
                .position(|byte| matches!(byte, b'{' | b';'))
                .unwrap_or(after.len());
            if spells_any(&after[..end], &names) {
                return true;
            }
        }
        rest = after;
    }
    false
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn is_identifier_byte(byte: u8) -> bool {
    byte == b'_' || byte.is_ascii_alphanumeric() || byte >= 0x80
}

#[derive(Default)]
struct ComposedTargets {
    // Binaries retain the conservative basename and unreadable-input check.
    binary_names: BTreeSet<String>,
    literal_modules: BTreeSet<PathBuf>,
}

/// What one file adds to [`ComposedTargets`]. It is a function of the file's
/// path and bytes alone, so the files of a batch are read on the rayon
/// workers (the `#[path]` targets come from a parse) and absorbed afterwards;
/// both sets are unions, so the order of absorption cannot matter (#19570).
#[derive(Default)]
struct ComposedReading {
    binary_names: Vec<String>,
    literal_modules: Vec<PathBuf>,
}

impl ComposedTargets {
    fn read(file: &Path, bytes: &[u8]) -> Option<ComposedReading> {
        if !crate::analysis::workspace::composes_modules(bytes) {
            return None;
        }
        let mut reading = ComposedReading::default();
        let text = String::from_utf8_lossy(bytes);
        if text.contains("path")
            && let Some(directory) = file.strip_prefix(".").unwrap_or(file).parent()
            && let Some(targets) = crate::analysis::syntax::module_path_targets(&text)
        {
            reading
                .literal_modules
                .extend(targets.into_iter().filter_map(|target| {
                    let crate::analysis::facts::ModulePathTarget::Literal(literal) = target else {
                        return None;
                    };
                    crate::analysis::facts::resolve_relative_module_path(directory, &literal)
                }));
        }
        let mut spelled = false;
        // Every quote-delimited segment is read, not only the odd ones: an
        // earlier unpaired quote (an escaped quote in a string or comment) flips
        // parity, and a skipped real literal would leave a composed binary
        // confined. A code segment that happens to end in `.rs` only widens.
        for literal in text.split('"') {
            if let Some(name) = literal.strip_suffix(".rs") {
                let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
                reading.binary_names.push(format!("{base}.rs"));
                spelled = true;
            }
        }
        if !spelled {
            reading.binary_names.push("*".to_string());
        }
        Some(reading)
    }

    fn absorb(&mut self, reading: Option<ComposedReading>) {
        if let Some(reading) = reading {
            self.binary_names.extend(reading.binary_names);
            self.literal_modules.extend(reading.literal_modules);
        }
    }

    fn note(&mut self, file: &Path, bytes: &[u8]) {
        self.absorb(Self::read(file, bytes));
    }

    /// [`Self::note`] for every readable file of `files`, in batches bounded
    /// like the admission batches: the reads stay on this thread, in order
    /// (they go through the per-thread committed-source overlay), and each
    /// batch's readings run on the rayon workers.
    fn note_all(&mut self, root: &Path, files: &[PathBuf]) -> Result<(), String> {
        let mut next = 0;
        while next < files.len() {
            let mut loaded = Vec::with_capacity(ADMISSION_BATCH_FILES);
            let mut batch_bytes = 0usize;
            while next < files.len()
                && loaded.len() < ADMISSION_BATCH_FILES
                && batch_bytes < ADMISSION_BATCH_BYTES
            {
                let file = &files[next];
                next += 1;
                if let Some(bytes) = read_source(root, file)? {
                    batch_bytes = batch_bytes.saturating_add(bytes.len());
                    loaded.push((file, bytes));
                }
            }
            let readings: Vec<Option<ComposedReading>> = loaded
                .par_iter()
                .map(|(file, bytes)| Self::read(file, bytes))
                .collect();
            for reading in readings {
                self.absorb(reading);
            }
        }
        Ok(())
    }
}

fn identifier_tokens(text: &str) -> impl Iterator<Item = String> + '_ {
    identifier_runs(text.as_bytes()).map(|run| String::from_utf8_lossy(run).into_owned())
}

/// Names declared by `macro_rules! NAME` in `bytes`.
fn macro_rules_names(bytes: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(bytes);
    let mut names = Vec::new();
    let mut rest = text.as_ref();
    while let Some(at) = rest.find("macro_rules!") {
        rest = &rest[at + "macro_rules!".len()..];
        if let Some(name) = identifier_tokens(rest.trim_start()).next() {
            names.push(name);
        }
    }
    names
}

#[cfg(test)]
thread_local! {
    static MAIN_TOKEN_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static CALLER_MAP_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod reach_index_cache_tests;
