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
//!    `node_modules/`, `editors/`);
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

/// Authoritative context beyond package layout: declared Cargo targets,
/// the repository's explicit production-like opt-in, and registered
/// test-harness targets.
#[derive(Clone, Debug, Default)]
pub(crate) struct SourceRoleContext {
    /// Relative paths of files named by explicit `[[test]]` `path = ...`
    /// entries.
    pub(crate) declared_test_targets: BTreeSet<PathBuf>,
    /// Relative paths of files named by explicit `[[bench]]` `path = ...`
    /// entries.
    pub(crate) declared_bench_targets: BTreeSet<PathBuf>,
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
    classify(&normalized)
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
    if NON_SOURCE_DIRECTORIES
        .iter()
        .any(|name| has_component(name))
        || has_component("xtask")
    {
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
    let in_non_source_directory = normalize(path).components().any(|component| {
        component
            .as_os_str()
            .to_str()
            .is_some_and(|name| NON_SOURCE_DIRECTORIES.contains(&name))
    });
    (!in_non_source_directory).then_some(DiffOnlyCandidate::Declarable)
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
mod tests {
    use super::*;

    fn role(path: &str) -> SourceRole {
        classify(Path::new(path))
    }

    #[test]
    fn cargo_fuzz_harness_is_test_evidence_even_when_declared_as_a_bin() {
        // #11293: `fuzz/fuzz_targets/<name>.rs` is a declared `[[bin]]` of
        // the nested cargo-fuzz package, but it is harness surface and must
        // not seed production findings.
        for path in [
            "fuzz/fuzz_targets/fuzz_ryu.rs",
            "crates/core/fuzz/fuzz_targets/parse.rs",
            "fuzz\\fuzz_targets\\fuzz_ryu.rs",
            "./fuzz/fuzz_targets/fuzz_ryu.rs",
        ] {
            assert_eq!(role(path), SourceRole::TestEvidence, "{path}");
            let mut context = SourceRoleContext::empty();
            context
                .declared_production_sources
                .insert(PathBuf::from(path.replace('\\', "/")));
            assert!(!seeds_diff_probes(Path::new(path), &context), "{path}");
        }
        // Negative: lookalikes and ordinary production stay as they were.
        for path in [
            "src/fuzz/fuzz_targets_helper.rs",
            "fuzz_targets/standalone.rs",
            "src/fuzz_targets/lib.rs",
            "fuzz/src/lib.rs",
            // A library module that happens to live under `src/` is
            // production code even when declared and named like a harness.
            "src/fuzz/fuzz_targets/engine.rs",
            "prod/src/fuzz/fuzz_targets/engine.rs",
        ] {
            assert_ne!(role(path), SourceRole::TestEvidence, "{path}");
        }
        assert_eq!(
            role("prod/src/fuzz/fuzz_targets/engine.rs"),
            SourceRole::ProductionSubject
        );
        assert_eq!(
            role("src/fuzz/fuzz_targets/engine.rs"),
            SourceRole::ProductionSubject
        );
        assert_eq!(role("fuzz/src/lib.rs"), SourceRole::ProductionSubject);
    }

    #[test]
    fn test_surface_recognition_is_bounded_and_fail_closed() {
        // The bounded edit-surface recognition reuses the analyzer's
        // test-file notions: `tests`/`test` layout components plus the
        // per-language file-name conventions. Lookalike names fail closed.
        for accepted in [
            "tests/pricing.rs",
            "tests/helpers/mod.rs",
            "test/smoke.py",
            "src/test_login.py",
            "src/login_test.py",
            "src/login_test.rs",
            "src/login_tests.rs",
            "src/login_tests.py",
        ] {
            assert!(
                is_test_surface_path(accepted),
                "test surface `{accepted}` was refused"
            );
        }
        #[cfg(feature = "lang-typescript")]
        for accepted in [
            "src/cart.test.ts",
            "src/cart.spec.tsx",
            "src/app.test.js",
            "src/Header.test.jsx",
            "src/__tests__/Header.tsx",
            "cypress/e2e/checkout.cy.ts",
            "src/cart_test.ts",
            "src/cart.test.mts",
            "spec/requestContractSpec.js",
        ] {
            assert!(
                is_test_surface_path(accepted),
                "test surface `{accepted}` was refused"
            );
        }
        for rejected in [
            "src/production.rs",
            "src/testing.py",
            "lib/testutil.py",
            "atest/helper.py",
            "src/mod.rs",
            "tests.rs",
            "src/cart.ts",
            "src/contest.ts",
            "test-utils/helper.ts",
            "src/latest/feature.ts",
            "spec/helpers/setup.js",
            "src/specification.ts",
        ] {
            assert!(
                !is_test_surface_path(rejected),
                "non-test path `{rejected}` was accepted"
            );
        }
    }

    #[test]
    fn module_graph_orphans_seed_nothing_but_the_opt_in_still_wins() {
        // #4435: an unreached file never seeds, whatever its layout or
        // declared-root grant says; an explicit production-like opt-in is
        // the one authority above the module tree.
        let orphan = PathBuf::from("src/unused.rs");
        let declared = PathBuf::from("lib/stray.rs");
        let opted_in = PathBuf::from("src/opted_in.rs");
        let mut context = SourceRoleContext::empty();
        context.declared_production_sources.insert(declared.clone());
        context.production_like_targets.insert(opted_in.clone());
        assert!(seeds_diff_probes(&orphan, &context));
        assert!(seeds_diff_probes(&declared, &context));
        context.module_graph_orphans =
            BTreeSet::from([orphan.clone(), declared.clone(), opted_in.clone()]);
        assert!(!seeds_diff_probes(&orphan, &context));
        assert!(!seeds_diff_probes(&declared, &context));
        assert!(seeds_diff_probes(&opted_in, &context));
        assert!(seeds_diff_probes(Path::new("src/used.rs"), &context));
    }

    #[test]
    fn cargo_autodiscovery_shapes_govern_benches_and_examples() {
        // Cargo only discovers <dir>/<name>.rs and <dir>/<name>/main.rs;
        // nested src layouts below examples/benches are ordinary
        // production subjects (pre-#3283 behavior for
        // crates/ripr/examples/sample/src/lib.rs).
        assert_eq!(role("benches/exposure.rs"), SourceRole::BenchEvidence);
        assert_eq!(role("benches/perf/main.rs"), SourceRole::BenchEvidence);
        assert_eq!(role("examples/demo.rs"), SourceRole::ExampleEvidence);
        assert_eq!(role("examples/demo/main.rs"), SourceRole::ExampleEvidence);
        assert_eq!(
            role("examples/sample/src/lib.rs"),
            SourceRole::ProductionSubject
        );
        assert_eq!(
            role("benches/suite/src/lib.rs"),
            SourceRole::ProductionSubject
        );
    }

    #[test]
    fn repo_production_contract_carries_over_exactly() {
        // The retired path-predicate exclusions must all
        // carry into the role model: routing the repo production set
        // through the role cannot widen it (#3283 review finding).
        assert_eq!(
            role("xtask/src/main.rs"),
            SourceRole::FixtureOrReceiptEvidence
        );
        assert_eq!(role("src/tests.rs"), SourceRole::TestEvidence);
        assert_eq!(role("build.rs"), SourceRole::FixtureOrReceiptEvidence);
        assert_eq!(
            role("metrics/subjects/source.after.rs"),
            SourceRole::FixtureOrReceiptEvidence
        );
        // Production layouts stay production subjects and keep seeding —
        // pinned directly rather than against `classify` (which `role`
        // already calls), so a both-sides flip to evidence role fails
        // here — plus exactly one declared divergence: a nested src
        // layout under examples/ (e.g. ripr's own
        // `crates/ripr/examples/sample/src/lib.rs`) is not a
        // Cargo-discoverable example target, seeded production probes in
        // diff mode since the beginning, and stays a production subject.
        for path in ["src/lib.rs", "crates/x/src/lib.rs"] {
            assert_eq!(
                role(path),
                SourceRole::ProductionSubject,
                "production layout must retain its role for {path}"
            );
            assert!(
                role(path).seeds_production_findings(),
                "production role must seed findings for {path}"
            );
        }
        assert_eq!(
            role("examples/sample/src/lib.rs"),
            SourceRole::ProductionSubject,
            "declared divergence: nested-src demo crates stay production"
        );
    }

    #[test]
    fn layout_classifies_evidence_and_production() {
        assert_eq!(role("tests/pricing.rs"), SourceRole::TestEvidence);
        assert_eq!(role("crates/x/tests/it.rs"), SourceRole::TestEvidence);
        assert_eq!(role("benches/exposure.rs"), SourceRole::BenchEvidence);
        assert_eq!(role("examples/demo.rs"), SourceRole::ExampleEvidence);
        assert_eq!(
            role("fixtures/sample/input.rs"),
            SourceRole::FixtureOrReceiptEvidence
        );
        assert_eq!(role("src/lib.rs"), SourceRole::ProductionSubject);
        // Filename conventions alone never classify (#3283 acceptance):
        // an unconfirmed *_test.rs stays a production subject.
        assert_eq!(role("src/pricing_test.rs"), SourceRole::ProductionSubject);
        assert_eq!(role("src/test_pricing.rs"), SourceRole::ProductionSubject);
    }

    #[test]
    fn declared_targets_and_opt_in_override_layout() {
        let mut context = SourceRoleContext::empty();
        context
            .declared_test_targets
            .insert(PathBuf::from("src/contract_test.rs"));
        context
            .declared_bench_targets
            .insert(PathBuf::from("src/perf.rs"));
        context
            .production_like_targets
            .insert(PathBuf::from("tests/api_contract.rs"));

        assert_eq!(
            classify_with(Path::new("src/contract_test.rs"), &context),
            SourceRole::TestEvidence,
            "a declared [[test]] target confirms the convention"
        );
        assert_eq!(
            classify_with(Path::new("src/perf.rs"), &context),
            SourceRole::BenchEvidence
        );
        assert_eq!(
            classify_with(Path::new("tests/api_contract.rs"), &context),
            SourceRole::ProductionLikeTestInfrastructure,
            "the opt-in restores production analysis for the selected target only"
        );
        assert_eq!(
            classify_with(Path::new("tests/other.rs"), &context),
            SourceRole::TestEvidence,
            "the opt-in does not leak to sibling targets"
        );
        assert_eq!(
            classify_with(Path::new("src/unrelated_test.rs"), &context),
            SourceRole::ProductionSubject,
            "confirmation does not leak to undeclared filenames"
        );
    }

    #[test]
    fn harness_registrations_confirm_evidence_role_but_opt_in_wins() {
        // #3532: an exact registered harness target is evidence role even
        // outside the default layouts; the explicit production-like opt-in
        // stays a separate, stronger control; nothing leaks to siblings.
        let mut context = SourceRoleContext::empty();
        context
            .harness_targets
            .insert(PathBuf::from("src/custom_mimic.rs"));
        context
            .production_like_targets
            .insert(PathBuf::from("tests/opted_in.rs"));
        context
            .declared_test_targets
            .insert(PathBuf::from("src/contract_test.rs"));

        assert_eq!(
            classify_with(Path::new("src/custom_mimic.rs"), &context),
            SourceRole::TestEvidence,
            "a registered harness target is evidence role in any layout"
        );
        assert!(
            !classify_with(Path::new("src/custom_mimic.rs"), &context).seeds_production_findings(),
            "a registered harness target never seeds production seams"
        );
        assert_eq!(
            classify_with(Path::new("tests/opted_in.rs"), &context),
            SourceRole::ProductionLikeTestInfrastructure,
            "the production-like opt-in wins over harness role"
        );
        assert_eq!(
            classify_with(Path::new("tests/other.rs"), &context),
            SourceRole::TestEvidence
        );
        assert_eq!(
            classify_with(Path::new("src/undeclared.rs"), &context),
            SourceRole::ProductionSubject,
            "registration must not leak to unregistered files"
        );
        // Declared-target confirmation and harness registration agree on
        // evidence role; priority between them is not observable.
        assert_eq!(
            classify_with(Path::new("src/contract_test.rs"), &context),
            SourceRole::TestEvidence
        );
    }

    #[test]
    fn windows_paths_match_context_sets() {
        let mut context = SourceRoleContext::empty();
        context
            .declared_test_targets
            .insert(PathBuf::from("src/contract_test.rs"));
        assert_eq!(
            classify_with(Path::new("src\\contract_test.rs"), &context),
            SourceRole::TestEvidence,
            "normalized identity compares across separators"
        );
    }

    #[test]
    fn repo_automation_subjects_are_root_xtask_sources_only() {
        let subject = |path: &str| super::is_repo_automation_subject(Path::new(path), role(path));
        assert!(subject("xtask/src/windows_advisory.rs"));
        assert!(subject("xtask\\src\\main.rs"));
        // Evidence roles inside xtask keep their role.
        assert!(!subject("xtask/tests/help_hierarchy.rs"));
        assert!(!subject("xtask/src/tests.rs"));
        assert!(!subject("xtask/benches/scan.rs"));
        assert!(!subject("xtask/build.rs"));
        // A nested `xtask` segment is not repository automation.
        assert!(!subject("fixtures/case/input/xtask/src/main.rs"));
        assert!(!subject("crates/ripr/src/lib.rs"));
    }

    #[test]
    fn changed_automation_and_loose_files_seed_diff_probes() {
        // Build scripts seed only when a manifest declares them; the
        // `fixtures/` entry proves the non-source guard still wins.
        let mut context = SourceRoleContext::empty();
        for script in [
            "build.rs",
            "crates/ripr/build.rs",
            "examples/sample/build.rs",
            "xtask/build.rs",
            "tools/codegen.rs",
            "fixtures/entropy/input/build.rs",
        ] {
            context.build_scripts.insert(PathBuf::from(script));
        }
        for (path, seeds) in [
            ("crates/ripr/src/lib.rs", true),
            ("xtask/src/windows_advisory.rs", true),
            ("build.rs", true),
            ("crates/ripr/build.rs", true),
            ("crates\\ripr\\build.rs", true),
            ("examples/sample/build.rs", true),
            ("xtask/build.rs", true),
            ("tools/codegen.rs", true),
            // Undeclared: `build = false`, or no owning package.
            ("crates/other/build.rs", false),
            ("scripts/build.rs", false),
            ("tests/cli.rs", false),
            ("xtask/tests/cli.rs", false),
            ("xtask/tests/support/helpers.rs", false),
            ("fixtures/case/input/xtask/src/main.rs", false),
            ("xtask/fixtures/sample/src/lib.rs", false),
            ("metrics/panel/subjects/case/source.after.rs", false),
            ("scripts/tool.rs", false),
            ("crates/ripr/tests/cli.rs", false),
            ("benches/throughput.rs", false),
            ("benches/common/mod.rs", false),
            ("examples/demo.rs", false),
            ("examples/support/helpers.rs", false),
            ("fixtures/entropy/input/src/lib.rs", false),
            ("fixtures/entropy/input/build.rs", false),
            ("target/debug/build/out/generated.rs", false),
            ("editors/vscode/probe.rs", false),
        ] {
            assert_eq!(
                super::seeds_diff_probes(Path::new(path), &context),
                seeds,
                "{path}"
            );
        }
        assert!(
            !super::seeds_diff_probes(Path::new("build.rs"), &SourceRoleContext::empty()),
            "a build.rs no manifest declares must not seed"
        );
        // #6944: the seeded files outside the inventory name their shape;
        // production files (in the inventory) and unseeded files name none.
        for (path, shape) in [
            ("build.rs", Some(super::DiffOnlySource::BuildScript)),
            (
                "crates/ripr/build.rs",
                Some(super::DiffOnlySource::BuildScript),
            ),
            ("tools/codegen.rs", Some(super::DiffOnlySource::BuildScript)),
            (
                "xtask/src/windows_advisory.rs",
                Some(super::DiffOnlySource::RepoAutomation),
            ),
            ("crates/ripr/src/lib.rs", None),
            ("crates/other/build.rs", None),
            ("fixtures/entropy/input/build.rs", None),
            ("tests/cli.rs", None),
        ] {
            assert_eq!(
                super::diff_only_source(Path::new(path), &context),
                shape,
                "{path}"
            );
        }
        // Repo mode keeps loose files out of the production set; only the
        // changed-file surfaces widen.
        assert_eq!(
            classify(Path::new("build.rs")),
            SourceRole::FixtureOrReceiptEvidence
        );
    }

    #[test]
    fn declared_crate_roots_outside_src_seed_diff_probes() {
        // `[lib] path = "lib/odd.rs"` and `[[bin]] path = "tools/cli.rs"`:
        // Cargo compiles these roots, and Rust resolves the lib root's
        // out-of-line modules under `lib/`. A crate root beside its
        // manifest (`lib.rs`) contributes the file only, never the whole
        // package directory.
        let mut context = SourceRoleContext::empty();
        for source in [
            "lib/odd.rs",
            "lib/odd/helper.rs",
            "lib/helper.rs",
            "tools/cli.rs",
            "pkg/lib.rs",
            "lib/tests/odd.rs",
            "lib/fixtures/sample.rs",
        ] {
            context
                .declared_production_sources
                .insert(PathBuf::from(source));
        }
        for (path, seeds) in [
            ("lib/odd.rs", true),
            ("lib\\odd.rs", true),
            ("lib/odd/helper.rs", true),
            ("lib/helper.rs", true),
            ("tools/cli.rs", true),
            ("pkg/lib.rs", true),
            // Not declared: membership is exact, never a directory prefix.
            ("lib/other.rs", false),
            ("pkg/other.rs", false),
            ("library/odd.rs", false),
            ("scripts/tool.rs", false),
            // Evidence layouts and non-source directories still win, even
            // if a caller declared them.
            ("lib/tests/odd.rs", false),
            ("lib/fixtures/sample.rs", false),
        ] {
            assert_eq!(
                super::seeds_diff_probes(Path::new(path), &context),
                seeds,
                "{path}"
            );
        }
        assert!(
            !super::seeds_diff_probes(Path::new("lib/odd.rs"), &SourceRoleContext::empty()),
            "without the manifest declaration a loose file stays non-production"
        );
        // A declared root is in the repo inventory, so it is no diff-only
        // shape pilot would name as left out (#16045).
        assert_eq!(
            super::diff_only_source(Path::new("lib/odd.rs"), &context),
            None
        );
        assert_eq!(
            super::diff_only_source(Path::new("lib/fixtures/sample.rs"), &context),
            None
        );
        // The layout role is unchanged; the repo seam inventory lists the
        // declared root through `seeds_repo_seams` (#16045); a non-source
        // directory below it stays out.
        assert_eq!(
            classify(Path::new("lib/odd.rs")),
            SourceRole::FixtureOrReceiptEvidence
        );
        assert!(super::seeds_repo_seams(Path::new("lib/odd.rs"), &context));
        assert!(!super::seeds_repo_seams(
            Path::new("lib/fixtures/sample.rs"),
            &context
        ));
    }

    #[test]
    fn seeding_and_evidence_partitions_are_disjoint() {
        for value in [
            SourceRole::ProductionSubject,
            SourceRole::TestEvidence,
            SourceRole::BenchEvidence,
            SourceRole::ExampleEvidence,
            SourceRole::FixtureOrReceiptEvidence,
            SourceRole::ProductionLikeTestInfrastructure,
            SourceRole::UnknownRole,
        ] {
            // Production-like and plain production seed findings; every
            // evidence role and the reserved unknown do not.
            assert_eq!(
                value.seeds_production_findings(),
                matches!(
                    value,
                    SourceRole::ProductionSubject | SourceRole::ProductionLikeTestInfrastructure
                ),
                "{value:?}"
            );
            assert_eq!(
                value.is_evidence(),
                matches!(
                    value,
                    SourceRole::TestEvidence
                        | SourceRole::BenchEvidence
                        | SourceRole::ExampleEvidence
                        | SourceRole::FixtureOrReceiptEvidence
                ),
                "{value:?}"
            );
        }
    }
}
