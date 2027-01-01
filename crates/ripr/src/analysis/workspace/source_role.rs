//! Producer-owned source-role model for Rust files (#3213 / #3283, S2).
//!
//! One typed role replaces the split path predicates that diff probe
//! seeding, repo seam inventory, and evidence selection each re-derived
//! independently. The role is derived from authoritative context in
//! priority order:
//!
//! 1. explicit opt-in (`[analysis] production_like_targets` in
//!    `ripr.toml`) — a repository that intentionally treats a test-support
//!    target as production-like behavior restores ordinary production
//!    analysis for that target only;
//! 2. registered test-harness targets (`[analysis.test_harnesses]`,
//!    #3532) — exact configured custom-harness and registered-test-producer
//!    files are evidence role;
//! 3. declared Cargo targets (`[[test]]` / `[[bench]]` with an explicit
//!    `path = ...`) — confirms evidence role even outside the default
//!    `tests/` / `benches/` layouts, which is what lets a confirmed
//!    `*_test.rs` / `test_*.rs` convention carry evidence role while an
//!    unconfirmed filename stays a production subject;
//! 4. package layout (`tests/`, `benches/`, `examples/`) and the
//!    non-source directories (`fixtures/`, `target/`, `.git/`, `.ripr/`,
//!    `node_modules/`, `editors/`), where `target/`, `editors/` and `xtask/`
//!    below a `src` are module directories (#23446). A declared module
//!    below a source root can also share a directory name with a fixture,
//!    dependency, example or bench (#23710);
//! 5. everything else under a source layout is a production subject.
//!
//! A filename convention alone never classifies a file: without target
//! metadata or layout corroboration, `src/foo_test.rs` remains a
//! production subject.
//!
//! Evidence roles stay fully indexed — functions in test, bench, and
//! fixture files remain available for owner relation, activation input,
//! sink/oracle evidence, selectors, and receipts. They never seed
//! production findings. `TestFact` semantics are untouched: source role
//! never registers a helper as an executable test selector (#3273 kept
//! that separation for inline `#[cfg(test)]` modules; this module keeps
//! it for whole files).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// The producer-owned role of one source file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SourceRole {
    /// Ordinary production subject: seeds diff probes and repo seams.
    ProductionSubject,
    /// Cargo integration test (`tests/**` or a declared `[[test]]`
    /// target). Indexed evidence; never a production subject.
    TestEvidence,
    /// Cargo bench (`benches/**` or a declared `[[bench]]` target).
    /// Indexed evidence; harness plumbing seeds no obligations (#3283).
    BenchEvidence,
    /// Cargo example (`examples/**`). Indexed evidence, consistent with
    /// the repo production-set exclusion that already applies today.
    ExampleEvidence,
    /// Registered non-source directories (`fixtures/`, `target/`, `.git/`,
    /// `.ripr/`, `node_modules/`, `editors/`). Skipped by discovery;
    /// classified for a complete, typed model.
    FixtureOrReceiptEvidence,
    /// An explicitly opted-in test-infrastructure target that this
    /// repository treats as production-like behavior. Ordinary production
    /// analysis applies to this target only.
    ProductionLikeTestInfrastructure,
    /// Reserved for ambiguous inputs (generated files, custom harnesses)
    /// that no current producer classifies. Never silently treated as
    /// production: a future producer must name its evidence before any
    /// consumer relies on it. Constructed only by tests until a real
    /// producer exists.
    #[cfg(test)]
    UnknownRole,
}

impl SourceRole {
    /// Whether files with this role seed production findings (diff probes
    /// and repo seam subjects).
    pub(crate) fn seeds_production_findings(self) -> bool {
        matches!(
            self,
            Self::ProductionSubject | Self::ProductionLikeTestInfrastructure
        )
    }

    /// Whether files with this role are indexed evidence inputs.
    #[cfg(test)]
    pub(crate) fn is_evidence(self) -> bool {
        matches!(
            self,
            Self::TestEvidence
                | Self::BenchEvidence
                | Self::ExampleEvidence
                | Self::FixtureOrReceiptEvidence
        )
    }
}

/// What an admitted file's directory can change about its normal layout.
#[derive(Clone, Debug)]
struct DirectoryLayout {
    path: PathBuf,
    evidence: Option<SourceRole>,
    production_member: bool,
    in_test: bool,
}

/// Authoritative context beyond package layout: declared Cargo targets,
/// the repository's explicit production-like opt-in, and registered
/// test-harness targets.
#[derive(Clone, Debug, Default)]
pub(crate) struct SourceRoleContext {
    /// Relative paths of files named by explicit `[[test]]` `path = ...`
    /// entries.
    pub(crate) declared_test_targets: BTreeSet<PathBuf>,
    /// Relative paths of files named by explicit `[[bench]]` `path = ...`
    /// entries, plus the asked-about `src/` modules only such a target
    /// compiles (`apply_module_graph_evidence`, #21212).
    pub(crate) declared_bench_targets: BTreeSet<PathBuf>,
    /// Workspace decisions for files whose directory names alone are
    /// ambiguous. A missing layout means the walk skips the file.
    directory_layouts: BTreeMap<PathBuf, Option<DirectoryLayout>>,
    /// Relative paths opted in via `[analysis] production_like_targets`.
    pub(crate) production_like_targets: BTreeSet<PathBuf>,
    /// Relative paths registered via `[analysis.test_harnesses]` (#3532):
    /// exact configured custom-harness targets and registered test
    /// producers. Evidence role; the explicit production-like opt-in
    /// still wins over a harness registration.
    pub(crate) harness_targets: BTreeSet<PathBuf>,
    /// Relative paths of the build scripts Cargo actually compiles: a
    /// package's `build.rs` unless `package.build = false`, or the path
    /// `package.build` names. Only these seed changed-file probes outside
    /// a `src` layout.
    pub(crate) build_scripts: BTreeSet<PathBuf>,
    /// Relative paths of explicit `[lib]` / `[[bin]]` `path = ...` crate
    /// roots, plus the analyzed files the same package owns below a root
    /// that sits in its own directory (`lib/` for `[lib] path =
    /// "lib/foo.rs"`, where Rust resolves that root's modules). Cargo
    /// compiles them wherever they sit, so a changed one seeds probes even
    /// outside a `src` layout.
    pub(crate) declared_production_sources: BTreeSet<PathBuf>,
    /// Anchored library roots beside their manifests and the requested files
    /// each package owns. Kept deferred for manifest-only consumers.
    pub(crate) manifest_side_files: BTreeMap<PathBuf, BTreeSet<PathBuf>>,
    /// Relative paths the owning package's complete module-tree walk does
    /// not reach (#4435): no `mod`, `#[path]` or `include!` from any Cargo
    /// target root names them, so rustc never compiles them. They seed no
    /// diff probes whatever their layout says. Recorded only for the files a
    /// caller asks about (`apply_module_graph_evidence`).
    pub(crate) module_graph_orphans: BTreeSet<PathBuf>,
    /// Relative paths no resolved module edge reaches, but an out-of-line
    /// `mod` whose `#[path]` target is unresolved (a `cfg_attr` path) spells
    /// them as a candidate, mapped to that declaration's workspace-relative
    /// file and line. rustc may compile them, but ripr cannot compose their
    /// module context, so their evidence is incomplete. They still seed.
    pub(crate) module_graph_unresolved_routes: BTreeMap<PathBuf, (PathBuf, usize)>,
}

impl SourceRoleContext {
    /// Context-free classification is the `Default` context: layout rules
    /// only, no target metadata, no opt-in.
    pub(crate) fn empty() -> Self {
        Self::default()
    }

    /// Record the walk's answer for `target` (#23446), and neutralize
    /// evidence-directory names only where Cargo declares this exact module.
    pub(crate) fn record_directory_layouts<'a>(
        &mut self,
        workspace_root: &Path,
        files: impl IntoIterator<Item = &'a Path>,
    ) {
        let _scope = crate::analysis::syntax::run_memo::enter();
        for file in files {
            let file = normalize(file);
            let special = super::module_graph::is_directory_layout;
            if !file.ancestors().skip(1).any(special) {
                continue;
            }
            let mut layout = PathBuf::new();
            let mut prefix = PathBuf::new();
            let mut changed = false;
            let mut evidence = None;
            let mut production_member = false;
            let mut in_test = false;
            for part in file.components() {
                prefix.push(part);
                if !special(&prefix) {
                    layout.push(part);
                    continue;
                }
                let target = part.as_os_str() == "target";
                if target
                    && !super::discover::walk_skips_build_dir(
                        workspace_root,
                        &workspace_root.join(&prefix),
                    )
                {
                    changed = true;
                    layout.push("target_sources");
                    continue;
                }
                let members = super::module_graph::directory_modules(workspace_root, &prefix);
                let member = members.get(&file);
                if let Some(member) = member {
                    production_member |= member.role == SourceRole::ProductionSubject;
                    in_test |= member.ordinary_test_route();
                    if !member.role.seeds_production_findings() {
                        evidence = Some(member.role);
                    }
                }
                if target || member.is_some() {
                    changed = true;
                    layout.push("module_sources");
                } else {
                    layout.push(part);
                }
            }
            if changed {
                let entered = super::discover::walk_enters(workspace_root, &file);
                self.directory_layouts.insert(
                    file,
                    entered.then_some(DirectoryLayout {
                        path: layout,
                        evidence,
                        production_member,
                        in_test,
                    }),
                );
            }
        }
    }

    /// Only a declared production member may override triage's layout rule.
    /// Walking through an unmarked `target` alone proves no membership.
    pub(crate) fn confirmed_directory_production(&self, path: &Path) -> bool {
        matches!(self.directory_layouts.get(path), Some(Some(layout)) if layout.production_member)
            && classify(path) != SourceRole::ProductionSubject
            && classify_with(path, self) == SourceRole::ProductionSubject
    }

    /// A declared qa/examples/mod.rs does not imply a package named qa.
    /// Use the nearest manifest if neutralizing the name removes or moves
    /// the boundary. A spelling change alone (crates/target/) must keep
    /// the actual package identity.
    pub(crate) fn selection_package(&self, file: &Path) -> Option<String> {
        let package = super::classify::package_root(file)?;
        if let Some(Some(layout)) = self.directory_layouts.get(file)
            && super::classify::package_root(&layout.path).is_none_or(|prefix| {
                Path::new(&prefix).components().count() != Path::new(&package).components().count()
            })
        {
            return None;
        }
        Some(package)
    }

    /// A changed production module needs its package's integration tests
    /// even when its unit tests are switched off. For an unchanged file,
    /// expand selection only if the test build reaches the module.
    pub(super) fn unchanged_package(&self, file: &Path) -> Option<String> {
        match self.directory_layouts.get(file) {
            Some(Some(layout)) if layout.in_test => self.selection_package(file),
            _ => super::classify::package_root(file),
        }
    }

    fn layout_path<'a>(&'a self, path: &'a Path) -> Option<&'a Path> {
        match self.directory_layouts.get(path) {
            Some(layout) => layout.as_ref().map(|layout| layout.path.as_path()),
            None => Some(path),
        }
    }
}

/// Classify a workspace-relative path with full authoritative context
/// (priority: opt-in, declared targets, layout, production default).
pub(crate) fn classify_with(path: &Path, context: &SourceRoleContext) -> SourceRole {
    let normalized = normalize(path);
    if context.production_like_targets.contains(&normalized) {
        return SourceRole::ProductionLikeTestInfrastructure;
    }
    if context.harness_targets.contains(&normalized) {
        return SourceRole::TestEvidence;
    }
    if context.declared_test_targets.contains(&normalized) {
        return SourceRole::TestEvidence;
    }
    if context.declared_bench_targets.contains(&normalized) {
        return SourceRole::BenchEvidence;
    }
    match context.directory_layouts.get(&normalized) {
        Some(Some(layout)) => layout.evidence.unwrap_or_else(|| classify(&layout.path)),
        Some(None) => SourceRole::FixtureOrReceiptEvidence,
        None => classify(&normalized),
    }
}

/// Bounded positive test-surface recognition over a portable repo-relative
/// path, for consumers that must authorize test-only edit surfaces (the
/// repair driver's edit-cage gate). It reuses the analyzer's existing
/// test-file notions rather than forking them: the `tests`/`test` layout
/// component shared by `rust_index::is_test_file` and the Python adapter's
/// `is_test_file`, the TypeScript preview adapter's `is_test_file` (Jest,
/// Vitest, Node, Cypress, Jasmine, and `__tests__` conventions), plus the
/// Rust and Python file-name conventions — `test_*.py` prefixes and
/// `*_test.py`/`*_tests.py`/`*_test.rs`/`*_tests.rs` suffixes.
///
/// The recognition is deliberately bounded and case-sensitive so lookalike
/// names fail closed: `src/testing.py`, `lib/testutil.py`, `src/contest.ts`,
/// and unusual casing are refused. This is role-derived evidence for an
/// authorization decision; consumers keep the policy (what to refuse and what
/// to name in the diagnostic) on their side.
pub(crate) fn is_test_surface_path(path: &str) -> bool {
    let normalized = path.replace('\\', "/");
    if normalized
        .split('/')
        .any(|component| component == "tests" || component == "test")
    {
        return true;
    }
    #[cfg(feature = "lang-typescript")]
    if crate::analysis::language::is_test_file(Path::new(&normalized)) {
        return true;
    }
    let file_name = normalized.rsplit('/').next().unwrap_or_default();
    if file_name.ends_with("_test.rs")
        || file_name.ends_with("_tests.rs")
        || file_name.ends_with("_test.py")
        || file_name.ends_with("_tests.py")
    {
        return true;
    }
    file_name.starts_with("test_") && file_name.ends_with(".py")
}

/// Test-surface recognition with manifest authority (#15910): a path
/// [`is_test_surface_path`] accepts, or the entry file of a Cargo `[[test]]`
/// target the nearest package manifest declares outside the test layouts
/// (`[[test]] path = "spec/pricing.rs"`).
///
/// The analysis already relates tests in such a file, so the repair route
/// must be able to name it as the test to edit. The manifest half is
/// deliberately narrow and fails closed:
///
/// - only a Rust file at a clean root-relative path;
/// - only a file the layout does not read as production or as another
///   target's evidence (`src/**`, `benches/`, `examples/`, `xtask/`, and the
///   non-source directories never qualify, whatever the manifest says);
/// - only a target `cargo test` builds and runs through libtest, that the
///   manifest names as no other target's root
///   ([`MemberCrates::is_declared_test_only_entry`]).
///
/// The manifest is read where the analysis reads it (the committed-source
/// overlay when one is active, the working tree otherwise).
///
/// [`MemberCrates::is_declared_test_only_entry`]: crate::analysis::facts::member_crates::MemberCrates::is_declared_test_only_entry
pub(crate) fn is_test_surface(root: &Path, path: &str) -> bool {
    is_test_surface_path(path) || is_declared_cargo_test_surface(root, path)
}

/// The manifest half of [`is_test_surface`].
pub(crate) fn is_declared_cargo_test_surface(root: &Path, path: &str) -> bool {
    let normalized = path.replace('\\', "/");
    is_declared_cargo_test_surface_in(
        &crate::analysis::facts::member_crates::MemberCrates::new(root),
        Path::new(&normalized),
    )
}

/// [`is_declared_cargo_test_surface`] against an analysis's own manifest
/// authority, for the producer that records the answer on a related test
/// (`TestKind::DeclaredIntegration`).
pub(crate) fn is_declared_cargo_test_surface_in(
    member_crates: &crate::analysis::facts::member_crates::MemberCrates,
    relative: &Path,
) -> bool {
    if relative.extension() != Some(std::ffi::OsStr::new("rs"))
        || !relative
            .components()
            .all(|component| matches!(component, std::path::Component::Normal(_)))
        || is_test_surface_path(&relative.to_string_lossy())
    {
        return false;
    }
    let layout_owned = relative.components().any(|component| {
        let name = component_name(&component);
        name == "src"
            || name == "xtask"
            || name == "benches"
            || name == "examples"
            || NON_SOURCE_DIRECTORIES.contains(&name.as_str())
    });
    if layout_owned || classify(relative).seeds_production_findings() {
        return false;
    }
    member_crates.is_declared_test_only_entry(relative)
}

/// Layout-only classification (context-free base shared by every
/// consumer, including surfaces without Cargo metadata at hand).
///
/// Expects a workspace-relative path; absolute inputs keep their
/// components and still classify, but context-set membership is keyed on
/// the workspace-relative normalized identity.
///
/// The production-subject rules carry over the retired pre-#3283
/// path-predicate contract exactly: a production subject
/// requires a `src` component, is not named `tests.rs`, and is not under
/// `xtask/` or a non-source directory. Anything the old repo predicate
/// excluded stays non-production here, so routing the repo production
/// set through this model cannot widen it.
/// Registered non-source directories. Files under them are evidence for
/// every surface, including diff seeding.
const NON_SOURCE_DIRECTORIES: [&str; 6] = [
    "fixtures",
    "target",
    ".git",
    ".ripr",
    "node_modules",
    "editors",
];

pub(crate) fn classify(path: &Path) -> SourceRole {
    let normalized = normalize(path);
    let components = normalized.components().collect::<Vec<_>>();
    let has_component = |name: &str| {
        components
            .iter()
            .any(|component| component_name(component) == name)
    };
    if has_component("tests") {
        return SourceRole::TestEvidence;
    }
    // A cargo-fuzz harness (`fuzz/fuzz_targets/<name>.rs`) is test-like
    // surface: its `[[bin]]` roots are Cargo-compiled, but a harness arm is
    // not product behavior a test is meant to pin (#11293). Decided at the
    // layout level so a declared `[[bin]] path` cannot promote it back to a
    // production edit target.
    // The harness directory is a package-root sibling of `src/`, so the pair
    // must precede any `src` component: a library module that merely lives at
    // `src/fuzz/fuzz_targets/` is ordinary production code and stays analyzed.
    let first_src = components
        .iter()
        .position(|component| component_name(component) == "src")
        .unwrap_or(components.len());
    if components.windows(2).take(first_src).any(|pair| {
        component_name(&pair[0]) == "fuzz" && component_name(&pair[1]) == "fuzz_targets"
    }) {
        return SourceRole::TestEvidence;
    }
    // Cargo autodiscovery shapes govern `benches/` and `examples/`:
    // Cargo only finds `<dir>/<name>.rs` and `<dir>/<name>/main.rs`. A
    // path like `examples/sample/src/lib.rs` is NOT discoverable as an
    // example target and stays a production subject — matching the
    // pre-#3283 diff behavior for nested fixtures. `tests/` keeps the
    // broader any-segment rule: in-src module dirs named `tests` are
    // pinned as evidence by existing contracts (#3273 era).
    if cargo_discoverable_under(&components, "benches") {
        return SourceRole::BenchEvidence;
    }
    if cargo_discoverable_under(&components, "examples") {
        return SourceRole::ExampleEvidence;
    }
    if in_non_source_directory(&components) {
        return SourceRole::FixtureOrReceiptEvidence;
    }
    // A file whose stem is exactly `tests` (e.g. `src/tests.rs`) is the
    // module aggregate for inline tests — the pre-#3283 production
    // predicate excluded it and the pin in `workspace::classify` still
    // does.
    if normalized.file_stem().is_some_and(|stem| stem == "tests") {
        return SourceRole::TestEvidence;
    }
    // Production requires a `src` layout: loose root files (build.rs,
    // metrics subjects) were never repo production subjects and stay
    // non-production here.
    if !has_component("src") {
        return SourceRole::FixtureOrReceiptEvidence;
    }
    SourceRole::ProductionSubject
}

/// Whether a changed file is repository automation source that the Rust
/// diff loop still probes. `xtask/` is evidence role for repo-mode
/// indexing, but a *changed* automation source file is reviewed behavior:
/// the pre-#3283 diff loop seeded probes for every non-test changed file,
/// and `diff_analysis_seeds_probes_for_changed_repo_automation_files` pins
/// the p1745 regression where a 329-line `xtask/` diff yielded no probes.
///
/// The exemption is narrow: only the root `xtask/` directory, only files
/// whose resolved role is the `xtask` catch-all (declared targets and
/// harness registrations still win), and only paths the layout would
/// treat as production inside `xtask/`. `xtask/tests/**`, `tests.rs`
/// stems, autodiscovered benches/examples, and non-`src` files keep
/// their evidence role; an `xtask` segment nested under `fixtures/` or
/// any other directory is not repository automation.
fn is_repo_automation_subject(path: &Path, role: SourceRole) -> bool {
    if role != SourceRole::FixtureOrReceiptEvidence {
        return false;
    }
    let normalized = normalize(path);
    normalized
        .strip_prefix("xtask")
        .is_ok_and(|inner| classify(inner) == SourceRole::ProductionSubject)
}

/// Whether a *changed* Rust file at this path seeds diff probes, and so
/// whether the editor may pin its findings as line-local diagnostics.
///
/// This is the one authority for both surfaces: the Rust diff loop and the
/// LSP out-of-scope partition must agree, or the editor silently drops
/// findings the CLI reports. Production roles seed. Three evidence-role
/// shapes also seed when changed, because Cargo compiles them and a change
/// there is reviewed behavior rather than data:
///
/// - repository automation (`xtask/`, see [`is_repo_automation_subject`]);
/// - Cargo build scripts, which sit outside any `src` layout. Only the
///   script a package manifest actually builds counts
///   ([`SourceRoleContext::build_scripts`]): a `build.rs` under
///   `package.build = false`, or outside any package, is never compiled;
/// - crate roots a manifest declares outside `src` (`[lib] path =
///   "lib/foo.rs"`) and the files that package owns below such a root
///   ([`SourceRoleContext::declared_production_sources`]).
///
/// A file the owning package's complete module-tree walk does not reach
/// ([`SourceRoleContext::module_graph_orphans`]) seeds nothing, whatever its
/// layout (#4435).
///
/// Repo mode keeps build scripts and `xtask/` out of the seam inventory and
/// lists declared roots outside `src` ([`seeds_repo_seams`]). Registered
/// non-source directories (`fixtures/`, `target/`, ...) stay evidence even inside
/// `xtask/`, and other loose non-`src` files (panel subjects under
/// `metrics/`, for example) are data Cargo never compiles.
pub(crate) fn seeds_diff_probes(path: &Path, context: &SourceRoleContext) -> bool {
    match classify_with(path, context) {
        // The explicit opt-in still wins; every other role needs a module
        // tree that compiles the file.
        SourceRole::ProductionLikeTestInfrastructure => true,
        _ if context.module_graph_orphans.contains(&normalize(path)) => false,
        role if role.seeds_production_findings() => true,
        _ => declared_outside_src(path, context) || diff_only_source(path, context).is_some(),
    }
}

/// Whether `path` enters the repo seam inventory: a production role, or a
/// crate root a manifest declares outside `src` and the files that package
/// owns below it. A declared root is a library or binary target like
/// `src/lib.rs`, so its seams are repairable from the package's tests, and
/// `ripr check` offers a repair start only for a spot this inventory lists
/// (#16045). Build scripts and `xtask/` stay out ([`DiffOnlySource`]): no
/// test target exercises them, so a ranked seam there could never be
/// repaired.
pub(crate) fn seeds_repo_seams(path: &Path, context: &SourceRoleContext) -> bool {
    classify_with(path, context).seeds_production_findings() || declared_outside_src(path, context)
}

/// A crate root a manifest declares outside `src`, or a file below it, that
/// no module-graph evidence orphans and no manifest builds as a build script.
fn declared_outside_src(path: &Path, context: &SourceRoleContext) -> bool {
    let normalized = normalize(path);
    matches!(
        diff_only_candidate(path, context),
        Some(DiffOnlyCandidate::Declarable)
    ) && !context.module_graph_orphans.contains(&normalized)
        && !context.build_scripts.contains(&normalized)
        && context.declared_production_sources.contains(&normalized)
}

/// The evidence-role shapes [`seeds_diff_probes`] seeds when changed but
/// repo mode keeps out of the seam inventory. Pilot names the shape when a
/// change lands in one, so a change `ripr check` analyzes is not read as a
/// change with no seams (#6944).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DiffOnlySource {
    /// A `build.rs` (or `package.build` script) a manifest builds.
    BuildScript,
    /// Repository automation under the root `xtask/`.
    RepoAutomation,
}

/// Which diff-only shape `path` is, if any: `None` for production files and
/// declared roots outside `src` (they are in the inventory, #16045), test
/// evidence, data, and files no module tree reaches.
pub(crate) fn diff_only_source(path: &Path, context: &SourceRoleContext) -> Option<DiffOnlySource> {
    let normalized = normalize(path);
    if context.module_graph_orphans.contains(&normalized) {
        return None;
    }
    match diff_only_candidate(path, context)? {
        DiffOnlyCandidate::Automation => Some(DiffOnlySource::RepoAutomation),
        DiffOnlyCandidate::Declarable if context.build_scripts.contains(&normalized) => {
            Some(DiffOnlySource::BuildScript)
        }
        DiffOnlyCandidate::Declarable => None,
    }
}

/// Whether `path` could be a [`DiffOnlySource`] under some module-graph
/// evidence. This reads only what the module-graph pass leaves unchanged
/// (it updates declared roots and orphans), so a caller can skip that pass,
/// which may scan the whole corpus, for every file that fails here.
pub(crate) fn may_be_diff_only_source(path: &Path, context: &SourceRoleContext) -> bool {
    diff_only_candidate(path, context).is_some()
}

enum DiffOnlyCandidate {
    /// Root `xtask/` automation.
    Automation,
    /// A build script or declared root, depending on the manifests.
    Declarable,
}

fn diff_only_candidate(path: &Path, context: &SourceRoleContext) -> Option<DiffOnlyCandidate> {
    let role = classify_with(path, context);
    if role != SourceRole::FixtureOrReceiptEvidence {
        return None;
    }
    if is_repo_automation_subject(path, role) {
        return Some(DiffOnlyCandidate::Automation);
    }
    let normalized = normalize(path);
    let layout = context.layout_path(&normalized)?;
    let components = layout.components().collect::<Vec<_>>();
    (!in_registered_directory(&components)).then_some(DiffOnlyCandidate::Declarable)
}

/// Whether a directory of `components` is a registered non-source directory
/// or the repository automation one. `target`, `editors` and `xtask` below a
/// `src` are module names (#23446).
fn in_non_source_directory(components: &[std::path::Component]) -> bool {
    in_registered_directory(components)
        || components
            .iter()
            .take_while(|component| component_name(component) != "src")
            .any(|component| component_name(component) == "xtask")
}

fn in_registered_directory(components: &[std::path::Component]) -> bool {
    let names = components.iter().map(component_name).collect::<Vec<_>>();
    let names = names.iter().map(String::as_str).collect::<Vec<_>>();
    names.iter().enumerate().any(|(index, name)| {
        let before = &names[..index];
        NON_SOURCE_DIRECTORIES.contains(name)
            && match *name {
                "target" => {
                    !super::discover::is_source_target_dir(before, names.get(index + 1).copied())
                }
                "editors" => !before.contains(&"src"),
                _ => true,
            }
    })
}

fn component_name(component: &std::path::Component) -> String {
    component.as_os_str().to_string_lossy().to_string()
}

/// Whether the path below a `dir` component matches a Cargo
/// autodiscovery target shape: `<dir>/<name>.rs` or
/// `<dir>/<name>/main.rs`.
pub(crate) fn cargo_discoverable_under(components: &[std::path::Component], dir: &str) -> bool {
    components.iter().enumerate().any(|(index, component)| {
        if component.as_os_str().to_string_lossy() != dir {
            return false;
        }
        let rest = &components[index + 1..];
        match rest.len() {
            1 => rest[0].as_os_str().to_string_lossy().ends_with(".rs"),
            2 => component_name(&rest[0]) != "src" && component_name(&rest[1]) == "main.rs",
            _ => false,
        }
    })
}

/// Workspace-relative, forward-slashed identity used by every context
/// set, so Windows and POSIX paths compare equal.
fn normalize(path: &Path) -> PathBuf {
    let text = path.to_string_lossy().replace('\\', "/");
    PathBuf::from(text)
}

#[cfg(test)]
mod tests;
