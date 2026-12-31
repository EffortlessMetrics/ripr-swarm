//! Package-root and workspace (monorepo) discovery for the TypeScript preview adapter.
//!
//! Given a TypeScript test file path and the repo workspace root, this module
//! resolves manifest-backed facts:
//!
//! - `package_root` — nearest ancestor directory containing `package.json`
//! - `workspace_root` — nearest ancestor with `pnpm-workspace.yaml`, OR a
//!   `package.json` with an array or object `"workspaces"` field; falls back to
//!   `package_root` when no monorepo indicator is found.
//! - `framework_hint` — detected from `package.json` dependencies / devDeps
//!   (jest / vitest / bun-types / mocha / @types/node).
//! - `runner_hint` — detected from `scripts.test` and lockfile presence.
//! - `confidence` — reflects the quantity and quality of manifest evidence.
//! - `limitations` — named limitations when required evidence is absent.
//!
//! **Fail-closed rule (non-negotiable):** when no `package.json` is found for
//! a test file, `package_root` stays `None` and a
//! `typescript_package_root_unresolved` limitation is emitted. No value is
//! ever invented from the file extension alone.

use super::*;

mod pnpm_root_vitest;
mod workspace_vitest;
pub(crate) use pnpm_root_vitest::{PnpmRootVitest, TestRunnerImport};
pub(crate) use workspace_vitest::{WorkspaceVitest, direct_vitest_lines, file_has_direct_vitest};

// ─── Public types ─────────────────────────────────────────────────────────────

/// Manifest-backed discovery facts for one TypeScript test file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PackageDiscovery {
    /// Nearest ancestor directory that contains a `package.json`, if found.
    pub(crate) package_root: Option<PathBuf>,
    /// Nearest ancestor with monorepo indicators; falls back to `package_root`.
    pub(crate) workspace_root: Option<PathBuf>,
    /// Framework detected from manifest deps/devDeps (evidence-backed only).
    pub(crate) framework_hint: Option<TsFramework>,
    /// `framework_hint` is `node:test` only because the manifest lists
    /// `@types/node`, and `scripts.test` does not start Node's test runner.
    /// Those are typings that any Node package carries, so the hint holds only
    /// for a test file that names `node:test` itself
    /// ([`Self::for_test_file`], #20823).
    pub(crate) node_test_from_typings_only: bool,
    /// `framework_hint` comes only from a script that is not `scripts.test`
    /// (#22857). Another script may run `node --test`, so the hint does not
    /// hold for a test file that names `node:test`.
    pub(crate) framework_from_named_script: bool,
    /// Runner detected from lockfile or `scripts.test` (evidence-backed only).
    pub(crate) runner_hint: Option<TsRunner>,
    /// `scripts.test` cannot run one named test file through `<pm> test --
    /// <file>`: it is missing, or npm's `npm init` placeholder (`echo "Error: no test
    /// specified" && exit 1`), or it chains several commands or dispatches to
    /// other scripts or a build tool (`pnpm run /^test:/`, `ng test`), which
    /// forward the file argument to the wrong command or reject it (#15624).
    pub(crate) test_script_rejects_file_arg: bool,
    /// A test framework named in this package's OWN manifest dependencies
    /// (jest / vitest / mocha / ava). The bare `node --test` and Bun signals
    /// do not count: `@types/node` and `bun-types` are typings, and the
    /// runner they imply is the analyzer's fallback rather than evidence that
    /// this package can run a test file (#17529).
    pub(crate) own_manifest_framework: Option<TsFramework>,
    /// A test framework named in this package's OWN config files
    /// (`jest.config.*`, `vitest.config.*`). The enclosing package's config
    /// may not collect this package's test, so a package that only configures
    /// a framework does not borrow the enclosing package's route (#17529).
    pub(crate) own_config_framework: Option<TsFramework>,
    /// This package's `scripts.test` exists, is not the npm-init placeholder
    /// and can take a file argument, or another script runs Vitest or Jest
    /// (#22857). This is distinct from
    /// `test_script_rejects_file_arg`, which is also true when the manifest
    /// names no test script at all (#15624, #17529).
    pub(crate) own_test_script_runs_file: bool,
    /// The runner and unquoted config path that `scripts.test` passes with
    /// `--config <path>`; the verify command passes the same config when the
    /// resolved framework is that runner, and is withheld when the path
    /// cannot be printed (#17346).
    pub(crate) script_framework_config: Option<(TsFramework, String)>,
    /// The Vitest configs of the scripts that `scripts.test` calls, when it
    /// calls more than one; the related test decides between them (#22942).
    pub(crate) called_script_configs: Vec<script_config::CalledConfig>,
    /// `scripts.test` as written in the manifest read at discovery time
    /// (original casing). Used for per-file verify when a Vitest dependency
    /// backs the framework hint but the script runs Node's test runner (#22346).
    pub(crate) package_test_script_raw: Option<String>,
    /// How much manifest/lockfile evidence backed the resolution.
    pub(crate) confidence: TsPackageConfidence,
    /// Named limitations emitted when required evidence is absent.
    pub(crate) limitations: Vec<TsPackageLimitation>,
}

impl PackageDiscovery {
    /// The discovery as it applies to one test file. A `node:test` framework
    /// read only from `@types/node` does not hold for a file that never names
    /// `node:test`: in a workspace whose root owns Vitest, `node --test` on
    /// such a file fails at startup (#20823). The framework is then unresolved,
    /// and the package manager's `scripts.test` stays the only route.
    pub(crate) fn for_test_file(mut self, names_node_test: bool) -> Self {
        if names_node_test || !self.node_test_from_typings_only {
            return self;
        }
        self.framework_hint = None;
        self.node_test_from_typings_only = false;
        self.limitations = resolution_limitations(0, self.runner_hint.is_some());
        self.confidence = resolution_confidence(0, self.runner_hint.is_some());
        self
    }

    /// The discovery for a test file that names `node:test`: a runner read only
    /// from a script of another name is not the one that runs it (#22857).
    pub(crate) fn for_node_test_file(mut self) -> Self {
        if self.framework_from_named_script {
            self.framework_hint = Some(TsFramework::NodeTest);
            self.framework_from_named_script = false;
        }
        self
    }

    /// The discovery for a test file of a runner that has no command here (ubq,
    /// #21703). The manifest's framework and package manager may belong to the
    /// package's other tests, and neither names this file's assertions.
    pub(crate) fn without_runner(mut self) -> Self {
        self.framework_hint = None;
        self.runner_hint = None;
        self.node_test_from_typings_only = false;
        self.limitations = resolution_limitations(0, false);
        self.confidence = resolution_confidence(0, false);
        self
    }

    /// Produce evidence lines suitable for appending to a `Finding`'s evidence
    /// vector.  The prefix `typescript_package_discovery:` lets the renderer
    /// and test assertions identify these lines without ambiguity.
    pub(crate) fn evidence_lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        if let Some(root) = &self.package_root {
            lines.push(format!(
                "typescript_package_root: {}",
                normalized_path(root)
            ));
        }
        if let Some(ws) = &self.workspace_root {
            lines.push(format!(
                "typescript_workspace_root: {}",
                normalized_path(ws)
            ));
        }
        if let Some(fw) = &self.framework_hint {
            lines.push(format!("typescript_framework_hint: {}", fw.as_str()));
            // `typescript_test_runner` is the detected test framework name — a
            // separate, dedicated evidence field (additive) that later steps
            // use to infer verify commands without re-parsing the manifest.
            lines.push(format!("typescript_test_runner: {}", fw.as_str()));
        }
        if let Some(runner) = &self.runner_hint {
            lines.push(format!("typescript_runner_hint: {}", runner.as_str()));
        }
        lines.push(format!(
            "typescript_package_confidence: {}",
            self.confidence.as_str()
        ));
        for limitation in &self.limitations {
            lines.push(format!(
                "typescript_package_limitation: {}",
                limitation.as_str()
            ));
        }
        lines
    }
}

// ─── Enums ────────────────────────────────────────────────────────────────────

/// Evidence-backed test framework.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TsFramework {
    Jest,
    Vitest,
    Bun,
    Mocha,
    NodeTest,
    /// Ava test runner (<https://github.com/avajs/ava>).
    Ava,
    /// Vitest behind the `vp test` command of Vite+
    /// (<https://github.com/voidzero-dev/vite-plus>). A package that also
    /// installs `vitest` itself reads as [`Self::Vitest`].
    VitePlus,
}

impl TsFramework {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Jest => "jest",
            Self::Vitest => "vitest",
            Self::Bun => "bun",
            Self::Mocha => "mocha",
            Self::NodeTest => "node_test",
            Self::Ava => "ava",
            Self::VitePlus => "vite-plus",
        }
    }
}

/// Evidence-backed test runner (lockfile / scripts.test heuristic).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TsRunner {
    Bun,
    Pnpm,
    Yarn,
    Npm,
}

impl TsRunner {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Bun => "bun",
            Self::Pnpm => "pnpm",
            Self::Yarn => "yarn",
            Self::Npm => "npm",
        }
    }
}

/// Confidence level for package discovery.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TsPackageConfidence {
    /// `package.json` found with framework + runner evidence.
    High,
    /// `package.json` found; only partial manifest evidence.
    Medium,
    /// `package.json` found but no framework or runner evidence.
    Low,
    /// No `package.json` found at all.
    None,
}

impl TsPackageConfidence {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
            Self::None => "none",
        }
    }
}

/// Named limitations produced when required manifest evidence is absent.
///
/// Variant names use a `Missing`/`NotFound` suffix so they are distinct from
/// the wire-format limitation strings (which retain the `_unresolved` suffix
/// for consumer compatibility).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TsPackageLimitation {
    /// No `package.json` ancestor was found for this test file.
    /// Wire name: `typescript_package_root_unresolved`.
    PackageRootNotFound,
    /// A `package.json` was found but no framework dep was detected.
    /// Wire name: `typescript_framework_hint_unresolved`.
    FrameworkHintMissing,
    /// A `package.json` was found, a framework is known, but no
    /// lockfile/script evidence identifies the package manager (npm/pnpm/yarn/bun).
    /// A test command IS derivable directly from the framework binary.
    /// Wire name: `typescript_package_manager_unresolved`.
    PackageManagerUnresolved,
    /// A `package.json` was found but no lockfile/script runner evidence AND
    /// no framework was detected — genuinely no command can be derived.
    /// Wire name: `typescript_runner_hint_unresolved`.
    RunnerHintMissing,
    /// Two or more distinct framework signals matched (e.g. both `jest` and
    /// `vitest` in `devDependencies`). The reported runner is the first match
    /// by fixed priority, which is arbitrary from the evidence — the
    /// limitation discloses the ambiguity and caps confidence at `medium`.
    /// Classification-neutral and additive: the priority pick is still
    /// emitted as `typescript_test_runner: <name>`.
    /// Wire name: `typescript_test_runner_ambiguous`.
    FrameworkAmbiguous,
    /// A `package.json` was found but exceeded the capped read limit, so its
    /// manifest evidence could not be inspected. Fail-closed: no root, no
    /// fabricated values.
    /// Wire name: `typescript_package_manifest_read_capped`.
    PackageManifestReadCapped,
}

impl TsPackageLimitation {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::PackageRootNotFound => "typescript_package_root_unresolved",
            Self::FrameworkHintMissing => "typescript_framework_hint_unresolved",
            Self::PackageManagerUnresolved => "typescript_package_manager_unresolved",
            Self::RunnerHintMissing => "typescript_runner_hint_unresolved",
            Self::FrameworkAmbiguous => "typescript_test_runner_ambiguous",
            Self::PackageManifestReadCapped => "typescript_package_manifest_read_capped",
        }
    }
}

// ─── Entry point ──────────────────────────────────────────────────────────────

/// Resolve package/workspace discovery facts for `test_file` relative to
/// `workspace_root`.
///
/// `test_file` may be relative (to `workspace_root`) or absolute.
/// This function only reads real on-disk manifests — no value is ever
/// fabricated from the file path alone.
pub(crate) fn resolve_package_discovery(
    test_file: &Path,
    workspace_root: &Path,
) -> PackageDiscovery {
    // Canonicalize to an absolute path so ancestor traversal is safe on every
    // platform.
    let absolute_test_file = if test_file.is_absolute() {
        test_file.to_path_buf()
    } else {
        workspace_root.join(test_file)
    };

    // Walk upward from the test file's directory to find the nearest package.json.
    let start_dir = match absolute_test_file.parent() {
        Some(dir) => dir.to_path_buf(),
        None => {
            return PackageDiscovery {
                package_root: None,
                workspace_root: None,
                framework_hint: None,
                node_test_from_typings_only: false,
                framework_from_named_script: false,
                runner_hint: None,
                test_script_rejects_file_arg: false,
                own_manifest_framework: None,
                own_config_framework: None,
                own_test_script_runs_file: false,
                script_framework_config: None,
                called_script_configs: Vec::new(),
                package_test_script_raw: None,
                confidence: TsPackageConfidence::None,
                limitations: vec![TsPackageLimitation::PackageRootNotFound],
            };
        }
    };

    let pkg_root = find_nearest_package_json(&start_dir, workspace_root);

    let Some(pkg_root) = pkg_root else {
        return PackageDiscovery {
            package_root: None,
            workspace_root: None,
            framework_hint: None,
            node_test_from_typings_only: false,
            framework_from_named_script: false,
            runner_hint: None,
            test_script_rejects_file_arg: false,
            own_manifest_framework: None,
            own_config_framework: None,
            own_test_script_runs_file: false,
            script_framework_config: None,
            called_script_configs: Vec::new(),
            package_test_script_raw: None,
            confidence: TsPackageConfidence::None,
            limitations: vec![TsPackageLimitation::PackageRootNotFound],
        };
    };

    // Read the package.json at that root (capped: an over-limit manifest is
    // disclosed as its own named limitation, not conflated with "not found").
    let pkg_json_path = pkg_root.join("package.json");
    let pkg_json_text = match read_config_capped(workspace_root, &pkg_json_path) {
        Ok(text) => text,
        Err(err) => {
            let limitation = if err.is_size_limit() {
                TsPackageLimitation::PackageManifestReadCapped
            } else {
                TsPackageLimitation::PackageRootNotFound
            };
            return PackageDiscovery {
                package_root: None,
                workspace_root: None,
                framework_hint: None,
                node_test_from_typings_only: false,
                framework_from_named_script: false,
                runner_hint: None,
                test_script_rejects_file_arg: false,
                own_manifest_framework: None,
                own_config_framework: None,
                own_test_script_runs_file: false,
                script_framework_config: None,
                called_script_configs: Vec::new(),
                package_test_script_raw: None,
                confidence: TsPackageConfidence::None,
                limitations: vec![limitation],
            };
        }
    };

    let signals = detect_framework_signals(&pkg_json_text);
    let framework_hint = signals.first().copied();
    let runner_hint_from_script = detect_runner_from_scripts(&pkg_json_text);

    // Detect monorepo workspace root: walk upward from pkg_root looking for
    // pnpm-workspace.yaml or a structural package.json "workspaces" marker.
    let ws_root =
        find_workspace_root(&pkg_root, workspace_root).unwrap_or_else(|| pkg_root.clone());

    // Detect runner from lockfile (checking at workspace_root and pkg_root).
    let runner_hint =
        detect_runner_from_lockfile(workspace_root, &pkg_root).or(runner_hint_from_script);

    let limitations = resolution_limitations(signals.len(), runner_hint.is_some());
    let confidence = resolution_confidence(signals.len(), runner_hint.is_some());

    // Convert absolute paths back to relative-from-workspace for stable output.
    let rel_pkg_root = to_relative(&pkg_root, workspace_root);
    let rel_ws_root = to_relative(&ws_root, workspace_root);

    // The manifest is parsed once here and the facts are shared by the two
    // own-tooling fields below, so a package's own framework and its own
    // runnable test script are read from one parse of the same bytes.
    let manifest_facts = parse_manifest_facts(&pkg_json_text);

    PackageDiscovery {
        package_root: Some(rel_pkg_root),
        workspace_root: Some(rel_ws_root),
        framework_hint,
        node_test_from_typings_only: signals == [TsFramework::NodeTest]
            && manifest_facts
                .as_ref()
                .is_some_and(node_test_is_named_by_typings_only),
        framework_from_named_script: manifest_facts.as_ref().is_some_and(|facts| {
            facts.runner_script.is_some()
                && own_framework_from_dependencies(&facts.dep_names).is_none()
                && !facts.dep_names.iter().any(|dep| dep == "bun-types")
        }),
        runner_hint,
        test_script_rejects_file_arg: manifest_test_script_is_placeholder(&pkg_json_text)
            || manifest_test_script_cannot_forward_file(&pkg_json_text),
        own_manifest_framework: manifest_facts
            .as_ref()
            .and_then(|facts| own_framework_from_dependencies(&facts.dep_names)),
        own_config_framework: detect_config_file_framework(&pkg_root),
        own_test_script_runs_file: own_test_script_runs_file(manifest_facts.as_ref()),
        script_framework_config: script_config::script_framework_config(&pkg_json_text),
        called_script_configs: script_config::called_configs(&pkg_json_text, &pkg_root),
        package_test_script_raw: package_json_test_script_raw(&pkg_json_text),
        confidence,
        limitations,
    }
}

/// `scripts.test` as written in the manifest (original casing), when the
/// manifest parses as JSON. Framework and runner heuristics keep using the
/// lowercased [`ManifestFacts::test_script`].
fn package_json_test_script_raw(pkg_json: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(pkg_json).ok()?;
    let object = value.as_object()?;
    object
        .get("scripts")
        .and_then(serde_json::Value::as_object)
        .and_then(|scripts| scripts.get("test"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
}

fn vitest_owned_test_script(discovery: &PackageDiscovery) -> Option<&str> {
    (discovery.framework_hint == Some(TsFramework::Vitest) && discovery.own_test_script_runs_file)
        .then_some(discovery.package_test_script_raw.as_deref())
        .flatten()
}

/// The limitations of a manifest that matched `framework_signals` distinct
/// frameworks and did or did not resolve a package manager.
fn resolution_limitations(
    framework_signals: usize,
    runner_resolved: bool,
) -> Vec<TsPackageLimitation> {
    let mut limitations = Vec::new();
    if framework_signals == 0 {
        limitations.push(TsPackageLimitation::FrameworkHintMissing);
    } else if framework_signals >= 2 {
        // Two or more DISTINCT framework signals matched (e.g. jest + vitest
        // devDeps). The reported runner is the first by fixed priority, which
        // is arbitrary from the evidence — disclose the ambiguity (additive,
        // classification-neutral) and cap confidence at `medium`.
        limitations.push(TsPackageLimitation::FrameworkAmbiguous);
    }
    if !runner_resolved {
        if framework_signals > 0 {
            // Framework is known: the framework binary IS the test runner, so a
            // verify command is derivable without the package manager.  Disclose
            // only that the package manager (npm/pnpm/yarn/bun) could not be
            // identified from lockfile evidence — this is an informational gap,
            // not a blocking one.
            limitations.push(TsPackageLimitation::PackageManagerUnresolved);
        } else {
            // Neither framework nor runner resolved: genuinely no command can be
            // derived.  Emit the strong fail-closed limitation.
            limitations.push(TsPackageLimitation::RunnerHintMissing);
        }
    }
    limitations
}

/// Ambiguous framework evidence is capped at Medium: the priority pick is a
/// guess from the manifest's point of view.
fn resolution_confidence(framework_signals: usize, runner_resolved: bool) -> TsPackageConfidence {
    match (framework_signals, runner_resolved) {
        (1, true) => TsPackageConfidence::High,
        (0, false) => TsPackageConfidence::Low,
        _ => TsPackageConfidence::Medium,
    }
}

/// Does nothing but `@types/node` point at `node:test`? A `scripts.test` that
/// runs `node` in any command (`node --test`, `node --import tsx --test`,
/// `node test/run.mjs`) or passes a `--test` flag to a loader (`tsx --test`)
/// is evidence of its own.
fn node_test_is_named_by_typings_only(facts: &ManifestFacts) -> bool {
    facts.dep_names.iter().any(|dep| dep == "@types/node")
        && !facts.test_script.as_ref().is_some_and(|script| {
            script
                .split(|c: char| c.is_whitespace() || matches!(c, ';' | '&' | '|' | '(' | ')'))
                .any(|word| matches!(word, "node" | "--test") || word.contains("node:test"))
        })
}

/// A test framework named in this package's OWN manifest dependencies.
///
/// The bare `node --test` and Bun signals do not count: `@types/node` and
/// `bun-types` are typings, and the runner they imply is the analyzer's
/// fallback rather than evidence that this package can run a test file
/// (#17529).
fn own_framework_from_dependencies(dep_names: &[String]) -> Option<TsFramework> {
    let has = |name: &str| dep_names.iter().any(|dep| dep == name);
    if has("jest") || has("@types/jest") || has("ts-jest") || has("babel-jest") {
        Some(TsFramework::Jest)
    } else if has("vitest") {
        Some(TsFramework::Vitest)
    } else if has("mocha") || has("@types/mocha") {
        Some(TsFramework::Mocha)
    } else if has("ava") {
        Some(TsFramework::Ava)
    } else if has("vite-plus") {
        Some(TsFramework::VitePlus)
    } else {
        None
    }
}

/// Does this manifest's `scripts.test` exist and can it take a file
/// argument? Distinct from `test_script_rejects_file_arg`, which is also
/// true when the manifest names no test script at all, and which is `false`
/// for a manifest that does not parse: here an unparseable or script-less
/// manifest names no runnable script (#15624, #17529).
///
/// A script of another name that runs Vitest or Jest counts as well (#22857).
///
/// The facts are the manifest parsed once by the caller, so the package's own
/// framework and its own runnable script are read from one parse of the same
/// bytes.
fn own_test_script_runs_file(facts: Option<&ManifestFacts>) -> bool {
    facts.is_some_and(|facts| {
        facts.runner_script.is_some()
            || facts.test_script.as_ref().is_some_and(|script| {
                !test_script_is_placeholder(script) && !test_script_cannot_forward_file(script)
            })
    })
}

/// Is `scripts.test` the placeholder `npm init` writes
/// (`echo "Error: no test specified" && exit 1`)? Running it through the
/// package manager can only fail, so it is no evidence of a runnable suite.
fn manifest_test_script_is_placeholder(pkg_json: &str) -> bool {
    parse_manifest_facts(pkg_json)
        .and_then(|facts| facts.test_script)
        .is_some_and(|script| test_script_is_placeholder(&script))
}

/// Is this `scripts.test` command the npm-init placeholder? Only the
/// complete npm-init script counts (the manifest reader lowercases it). Any
/// other script, including one that runs a real command before a
/// placeholder-like fallback
/// (`echo "running tests" && node test.js || (echo "..." && exit 1)`),
/// may run tests and stays runnable.
fn test_script_is_placeholder(script: &str) -> bool {
    matches!(
        script.trim(),
        r#"echo "error: no test specified" && exit 1"#
            | r#"echo 'error: no test specified' && exit 1"#
    )
}

/// Does `scripts.test` hand a trailing file argument to something other than
/// one test runner, or is it missing? `<pm> test -- <file>` appends the file to the end of the
/// script string, so:
///
/// - a chained script (`a && b`, `a; b`, `a | b`, `a || b`) gives the file to
///   the last command only, or to none that runs tests;
/// - a script dispatcher (`pnpm run /^test:/`, `npm run test:unit`,
///   `npm-run-all`, `run-s`, `concurrently`) forwards it to every matched
///   script, which reject it (#15624 nanoid: `Unknown argument --`);
/// - a build tool (`ng test`, `nx test`, `turbo run`, `lerna run`) wants its
///   own option (`ng test --include`), not a positional file.
///
/// Only consulted when no framework resolved; a detected framework gets its
/// own runner command and never runs `scripts.test`.
fn manifest_test_script_cannot_forward_file(pkg_json: &str) -> bool {
    // A manifest with no `scripts.test` has nothing for `<pm> test` to run
    // (`npm error Missing script: "test"`). An unparseable one stays as before.
    parse_manifest_facts(pkg_json).is_some_and(|facts| {
        facts
            .test_script
            .is_none_or(|script| test_script_cannot_forward_file(&script))
    })
}

fn script_commands(script: &str) -> Option<Vec<Vec<crate::agent::command_words::CommandWord>>> {
    crate::agent::command_words::tokenize_command_words(
        script,
        |ch, starts_word| ch == '#' && starts_word,
        |ch| matches!(ch, ';' | '|' | '&' | '\n' | '\r'),
    )
}

fn test_script_cannot_forward_file(script: &str) -> bool {
    let Some(commands) = script_commands(script) else {
        return true;
    };
    // Even a trailing separator (and therefore an empty final command)
    // keeps an appended file from reaching the runner.
    let [words] = commands.as_slice() else {
        return true;
    };
    let Some((first, second)) = script_executable(words) else {
        return true;
    };
    match first {
        "npm-run-all" | "npm-run-all2" | "run-s" | "run-p" | "concurrently" | "ng" | "nx"
        | "turbo" | "lerna" => true,
        "npm" | "pnpm" | "yarn" => {
            matches!(second, "run" | "run-script" | "-r" | "--recursive")
                || second.starts_with("--filter")
                || second.starts_with("--workspace")
        }
        _ => false,
    }
}

/// Find a command whose arguments we can interpret directly. The program in
/// `sh -c '...'` is opaque to both framework discovery and file forwarding.
fn script_executable(words: &[(String, bool)]) -> Option<(&str, &str)> {
    let mut tokens = words.iter().map(|(word, _)| word.as_str());
    // Shell assignments and env wrappers precede the executable. In
    // particular, appending a file to VAR=x sh -c 'runner' sets $0.
    let mut wrapped = false;
    let first = loop {
        let Some(word) = tokens.next() else {
            return (!wrapped).then_some(("", ""));
        };
        if word.split_once('=').is_some_and(|(name, _)| {
            !name.is_empty()
                && name.bytes().enumerate().all(|(i, b)| {
                    b == b'_' || b.is_ascii_alphabetic() || i > 0 && b.is_ascii_digit()
                })
        }) {
            wrapped = true;
            continue;
        }
        let command = word.rsplit(['/', '\\']).next().unwrap_or(word);
        // `exec`, `command`, `nohup` and `time` run the words after them, so
        // `exec sh -c '...'` is the same opaque program as `sh -c '...'`.
        if matches!(
            command,
            "env" | "cross-env" | "exec" | "command" | "nohup" | "time"
        ) {
            wrapped = true;
            continue;
        }
        if wrapped && word.starts_with('-') {
            // env options can consume or reinterpret subsequent arguments.
            return None;
        }
        break command;
    };
    let second = tokens.next().unwrap_or("");
    if matches!(first, "sh" | "bash" | "dash" | "zsh" | "ksh")
        && std::iter::once(second)
            .chain(tokens)
            .take_while(|arg| *arg != "--" && arg.starts_with(['-', '+']))
            // -o, -O and long options may consume a value before a later
            // command flag, as in bash -o pipefail -c 'node --test'.
            .any(|arg| arg.starts_with("--") || arg.contains(['c', 'o', 'O']))
    {
        return None;
    }
    Some((first, second))
}

/// JavaScript test declarations registered through a real `node:test` import.
/// Use the same lines for diff verification and workspace readiness (#17146).
pub(super) fn node_test_registration_lines(
    file: &Path,
    source: &str,
    tests: &[TypeScriptTest],
) -> std::collections::BTreeSet<usize> {
    let Some(first) = tests.first() else {
        return Default::default();
    };
    if !is_node_test_js(file)
        || !first
            .imports_in_file
            .iter()
            .any(|import| import.source == "node:test")
    {
        return Default::default();
    }
    let bindings = node_test_registration_bindings(source)
        .into_iter()
        .filter(|name| {
            let local = name.split('.').next().unwrap_or(name.as_str());
            first.imports_in_file.iter().any(|import| {
                import.source == "node:test"
                    && import.local == local
                    && (import.namespace
                        || import.imported.as_deref().is_none_or(|name| {
                            name == "default" || NODE_TEST_REGISTRATIONS.contains(&name)
                        }))
            })
        })
        .collect::<Vec<_>>();
    // #19946: a bare unbound harness-global registration call means a direct
    // `node --test <file>` would fail at startup, so withhold every line.
    if has_unbound_registration_call(source, &bindings) {
        return Default::default();
    }
    let lines = source.lines().collect::<Vec<_>>();
    tests
        .iter()
        .filter(|test| {
            test.line
                .checked_sub(1)
                .and_then(|index| lines.get(index))
                .is_some_and(|line| node_test_registration_line(line, &bindings))
        })
        .map(|test| test.line)
        .collect()
}

fn is_node_test_js(path: &Path) -> bool {
    // A TypeScript test needs a loader that the manifest did not establish.
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| matches!(ext, "js" | "mjs" | "cjs"))
}

/// Whether the test file names `node:test`, for [`PackageDiscovery::for_test_file`].
pub(crate) fn file_names_node_test(workspace_root: &Path, path: &Path) -> bool {
    read_config_capped(workspace_root, path).is_ok_and(|source| source.contains("node:test"))
}

/// Readiness has no individual related-test line. Count the file when one of
/// its parsed test declarations has the same runtime registration evidence.
pub(crate) fn file_has_node_test_registration(workspace_root: &Path, path: &Path) -> bool {
    if !is_node_test_js(path) {
        return false;
    }
    let Ok(source) = read_config_capped(workspace_root, path) else {
        return false;
    };
    source.contains("node:test")
        && !node_test_registration_lines(
            path,
            &source,
            &super::tests_extract::extract_tests(path, &source),
        )
        .is_empty()
}

/// Whether the call that opens `line` names one of `bindings`
/// (`test('x', ...)`, `it.only('x', ...)`, `nt.test('x', ...)`).
fn node_test_registration_line(line: &str, bindings: &[String]) -> bool {
    registration_callee(line)
        .is_some_and(|callee| bindings.iter().any(|binding| binding == &callee))
}

/// The callee that opens `line`, with a `.only`/`.skip`/`.todo` modifier
/// stripped (`describe.skip('x', ...)` reads as `describe`).
fn registration_callee(line: &str) -> Option<String> {
    let open = line.find('(')?;
    let head = line[..open].trim_end();
    // Step past the delimiter by its own width: it can be a multi-byte
    // character such as U+00A0 used as indentation.
    let start = head
        .char_indices()
        .rev()
        .find(|(_, ch)| !(ch.is_alphanumeric() || matches!(ch, '_' | '$' | '.')))
        .map_or(0, |(at, ch)| at + ch.len_utf8());
    let mut callee = &head[start..];
    for modifier in [".only", ".skip", ".todo"] {
        callee = callee.strip_suffix(modifier).unwrap_or(callee);
    }
    if callee.is_empty() {
        None
    } else {
        Some(callee.to_string())
    }
}

/// Keywords that open a statement which can bind a name. None of them can
/// begin a line inside an import clause or a destructuring pattern, so a line
/// that starts with one always ends the statement before it.
const BINDING_STATEMENT_KEYWORDS: [&str; 7] = [
    "import ",
    "export ",
    "const ",
    "let ",
    "var ",
    "function ",
    "async function ",
];

/// Statements of `text` joined across lines, so a clause that spans lines
/// (`import {\n test,\n} from 'node:test';`) reads as one statement. A
/// statement ends at its `;`, before a line that opens another binding
/// statement, or, without a semicolon, where it reads complete: an import at
/// its quoted module name, anything else once its brackets close. Adjacent
/// semicolonless imports therefore stay apart.
fn logical_statements(text: &str) -> Vec<String> {
    let mut statements = Vec::new();
    let mut current = String::new();
    let mut depth = 0isize;
    for raw in text.lines() {
        for piece in without_line_comment(raw).split_inclusive(';') {
            let piece = piece.trim();
            if piece.is_empty() {
                continue;
            }
            if BINDING_STATEMENT_KEYWORDS
                .iter()
                .any(|keyword| piece.starts_with(keyword))
            {
                if !current.is_empty() {
                    statements.push(std::mem::take(&mut current));
                }
                depth = 0;
            }
            if !current.is_empty() {
                current.push(' ');
            }
            current.push_str(piece);
            for ch in piece.chars() {
                match ch {
                    '(' | '[' | '{' => depth += 1,
                    ')' | ']' | '}' => depth -= 1,
                    _ => {}
                }
            }
            let complete = piece.ends_with(';')
                || if current.starts_with("import ") {
                    piece.ends_with(['\'', '"'])
                } else {
                    depth <= 0 && !piece.ends_with(['=', ','])
                };
            if complete {
                statements.push(std::mem::take(&mut current));
                depth = 0;
            }
        }
    }
    if !current.is_empty() {
        statements.push(current);
    }
    statements
}

/// `line` without a trailing `//` comment. Only a `//` that opens the line or
/// follows whitespace counts, so a URL in a string is kept.
fn without_line_comment(line: &str) -> &str {
    line.match_indices("//")
        .find(|(at, _)| {
            line[..*at]
                .chars()
                .next_back()
                .is_none_or(char::is_whitespace)
        })
        .map_or(line, |(at, _)| &line[..at])
}

fn contains_word(text: &str, word: &str) -> bool {
    text.split(|ch: char| !(ch.is_alphanumeric() || matches!(ch, '_' | '$')))
        .any(|token| token == word)
}

/// Does the import clause or binding pattern `clause` bind the local `name`?
/// `{ describe as group }` and `{ describe: group }` bind `group` only.
fn clause_binds(clause: &str, name: &str) -> bool {
    clause.split([',', '{', '}', '[', ']']).any(|part| {
        let part = part.trim();
        let local = part
            .rsplit_once(" as ")
            .or_else(|| part.rsplit_once(':'))
            .map_or(part, |(_, local)| local.trim());
        local == name
    })
}

/// Is `name` bound by an import, `require`, or declaration outside
/// `node:test` (for example `import { describe } from 'vitest'` or a local
/// `function describe`)? Such a name is not a harness global. Only the
/// binding side counts: `const suite = describe('x', ...)` binds no
/// `describe`.
fn registration_name_bound_elsewhere(text: &str, name: &str) -> bool {
    logical_statements(text).iter().any(|statement| {
        if names_node_test(statement) {
            return false;
        }
        let statement = statement.strip_prefix("export ").unwrap_or(statement);
        let statement = statement.strip_prefix("default ").unwrap_or(statement);
        if let Some(rest) = statement.strip_prefix("import ") {
            return rest
                .find(" from ")
                .is_some_and(|at| clause_binds(&rest[..at], name));
        }
        let function = statement.strip_prefix("async ").unwrap_or(statement);
        if let Some(rest) = function.strip_prefix("function ") {
            // The function's own name or one of its parameters.
            return contains_word(rest.split(')').next().unwrap_or(rest), name);
        }
        let declared = ["const ", "let ", "var "]
            .iter()
            .find_map(|keyword| statement.strip_prefix(keyword));
        if declared.is_none() && !statement.contains("require(") {
            return false;
        }
        let binding = declared.unwrap_or(statement);
        let binding = binding.trim_end_matches(';');
        clause_binds(binding.split('=').next().unwrap_or(binding), name)
    })
}

fn names_node_test(text: &str) -> bool {
    text.contains("'node:test'") || text.contains("\"node:test\"")
}

/// Does the file call a bare registration name (`test`, `it`, `describe`,
/// `suite`, with an optional modifier) that no `node:test` binding and no
/// other local binding supplies? #19946: under `node --test <file>` that
/// bare call is not defined, so a file that mixes an imported registration
/// with a harness global offers no direct command.
fn has_unbound_registration_call(text: &str, bindings: &[String]) -> bool {
    text.lines().any(|raw| {
        let line = raw.trim();
        if line.starts_with("//") {
            return false;
        }
        let Some(callee) = registration_callee(line) else {
            return false;
        };
        NODE_TEST_REGISTRATIONS.contains(&callee.as_str())
            && !bindings.iter().any(|binding| binding == &callee)
            && !registration_name_bound_elsewhere(text, &callee)
    })
}

const NODE_TEST_REGISTRATIONS: [&str; 4] = ["test", "it", "describe", "suite"];

/// The local names a JavaScript file binds to `node:test`'s registration
/// functions, read from `import` and `require` statements, including an
/// import clause that spans several lines (#19946).
fn node_test_registration_bindings(text: &str) -> Vec<String> {
    let mut bindings = Vec::new();
    for statement in logical_statements(text) {
        let line = statement.trim();
        if !names_node_test(line) {
            continue;
        }
        let clause = if let Some(rest) = line.strip_prefix("import ") {
            match rest.split_once(" from ") {
                // The binding comes from the import that names `node:test`.
                Some((clause, module))
                    if ["'node:test'", "\"node:test\""]
                        .iter()
                        .any(|name| module.trim_start().starts_with(name)) =>
                {
                    clause.trim()
                }
                _ => continue,
            }
        } else if line.contains("require(") {
            let Some(eq) = line.find('=') else {
                continue;
            };
            let lhs = line[..eq].trim();
            ["const ", "let ", "var "]
                .iter()
                .find_map(|keyword| lhs.strip_prefix(keyword))
                .unwrap_or(lhs)
                .trim()
        } else {
            continue;
        };
        let (default, named) = match (clause.find('{'), clause.rfind('}')) {
            (Some(open), Some(close)) if open < close => (
                clause[..open].trim().trim_end_matches(',').trim(),
                Some(&clause[open + 1..close]),
            ),
            _ => (clause, None),
        };
        if let Some(namespace) = default.strip_prefix("* as ") {
            let namespace = namespace.trim();
            bindings.extend(
                NODE_TEST_REGISTRATIONS
                    .iter()
                    .map(|name| format!("{namespace}.{name}")),
            );
        } else if !default.is_empty() {
            // The default export is `test`; `test.it` and friends alias it.
            bindings.push(default.to_string());
            bindings.extend(
                NODE_TEST_REGISTRATIONS
                    .iter()
                    .map(|name| format!("{default}.{name}")),
            );
        }
        for spec in named.into_iter().flat_map(|named| named.split(',')) {
            let spec = spec.trim();
            // `{ test as check }` (import) or `{ test: check }` (require).
            let (imported, local) = spec
                .split_once(" as ")
                .or_else(|| spec.split_once(':'))
                .map_or((spec, spec), |(imported, local)| {
                    (imported.trim(), local.trim())
                });
            if NODE_TEST_REGISTRATIONS.contains(&imported) && !local.is_empty() {
                bindings.push(local.to_string());
            }
        }
    }
    bindings
}

// ─── Manifest helpers ─────────────────────────────────────────────────────────

/// Walk upward from `start` (inclusive) to `stop_at` (inclusive) looking for
/// the nearest `package.json`.  Returns `None` when the search exceeds
/// `stop_at` without finding one.
fn find_nearest_package_json(start: &Path, stop_at: &Path) -> Option<PathBuf> {
    let mut current = start.to_path_buf();
    loop {
        if crate::analysis::committed_source::is_file_at(&current.join("package.json")) {
            return Some(current);
        }
        // Stop when we have reached the workspace boundary or the filesystem root.
        if current == stop_at {
            // Check stop_at itself one last time (in case start == stop_at and
            // we need to include the workspace root).
            break;
        }
        match current.parent() {
            Some(parent) => current = parent.to_path_buf(),
            None => break,
        }
    }
    // One final check at stop_at.
    if crate::analysis::committed_source::is_file_at(&current.join("package.json")) {
        return Some(current);
    }
    None
}

/// Walk upward from `pkg_root` to `stop_at` looking for a monorepo indicator:
/// - a `pnpm-workspace.yaml` file, OR
/// - a `package.json` that contains a `"workspaces"` key.
///
/// Returns `None` when no monorepo root is found above `pkg_root`.
fn find_workspace_root(pkg_root: &Path, stop_at: &Path) -> Option<PathBuf> {
    // Start from the parent of pkg_root (we already know pkg_root is a
    // package root, not the workspace root, unless it's also the mono-root).
    let mut current = pkg_root.to_path_buf();
    // Check current dir (pkg_root) first — it may also be the monorepo root.
    loop {
        if current.join("pnpm-workspace.yaml").is_file() {
            return Some(current.clone());
        }
        if let Ok(text) = read_config_capped(stop_at, &current.join("package.json"))
            && json_declares_workspace(&text)
        {
            return Some(current.clone());
        }
        if current == stop_at {
            break;
        }
        match current.parent() {
            Some(parent) => current = parent.to_path_buf(),
            None => break,
        }
    }
    None
}

/// Detect the TypeScript/JavaScript test framework for a workspace root,
/// using the same signals the adapter's package discovery trusts (#2106):
/// `package.json` dependency/script evidence first (via [`detect_framework`]),
/// then config-file markers, then the bun lockfile. Fail-closed: `None` when
/// no signal matches — callers must report "not detected", never guess.
pub(crate) fn detect_framework_for_root(root: &Path) -> Option<TsFramework> {
    if let Ok(pkg_json) = read_config_capped(root, &root.join("package.json"))
        && let Some(framework) = detect_framework(&pkg_json)
    {
        return Some(framework);
    }
    framework_from_config_files(root)
}

/// The config-file and lockfile markers of [`detect_framework_for_root`].
fn framework_from_config_files(root: &Path) -> Option<TsFramework> {
    if let Some(framework) = detect_config_file_framework(root) {
        return Some(framework);
    }
    // Both bun lockfile names count, matching the adapter's runner
    // detection: bun.lockb (binary) and bun.lock (text) (#2106 review).
    if root.join("bun.lockb").exists() || root.join("bun.lock").exists() {
        return Some(TsFramework::Bun);
    }
    None
}

/// A test framework named in this directory's OWN config files.
///
/// The enclosing package's config may not collect a nested package's test, so
/// a package that only configures a framework still names tooling of its own
/// and does not borrow the enclosing package's route (#17529). The Bun
/// lockfile is not a config file: it is the runner fallback, not tooling.
fn detect_config_file_framework(root: &Path) -> Option<TsFramework> {
    if [
        "jest.config.js",
        "jest.config.ts",
        "jest.config.mjs",
        "jest.config.cjs",
    ]
    .iter()
    .any(|file| root.join(file).exists())
    {
        return Some(TsFramework::Jest);
    }
    if ["vitest.config.ts", "vitest.config.js", "vitest.config.mjs"]
        .iter()
        .any(|file| root.join(file).exists())
    {
        return Some(TsFramework::Vitest);
    }
    None
}

/// Candidate test runners whose registrations ripr does not read (#16962).
/// Dependency names match exactly or, for `*` entries, by prefix. A candidate
/// is flagged only when `admission::models_runner_source` also says ripr does
/// not model it, so the recognised set stays owned by admission rather than
/// by a second hand-maintained list here. Not candidates, because ripr
/// already reads them: `uvu`, `ubqtest`, `tape`, `tap`, `@tapjs/*` and `@playwright/test`
/// (admission's runner modules), and `cypress` and `jasmine` (global
/// `describe`/`it` registrations).
const UNMODELLED_RUNNER_CANDIDATES: &[&str] = &[
    "qunit",
    "zora",
    "@playwright/experimental-ct-*",
    "@japa/runner",
];

/// Executables of those candidates as a `scripts.test` command word.
const UNMODELLED_RUNNER_COMMANDS: &[&str] = &["qunit", "zora"];

/// Dependencies that name a runner (or its typings and plugins) ripr models,
/// beyond the ones admission reads as imports.
/// An entry ending in `/` matches by prefix, any other exactly.
const RECOGNIZED_RUNNER_DEPS: &[&str] = &[
    "jest",
    "jest-cli",
    "@jest/",
    "@types/jest",
    "ts-jest",
    "babel-jest",
    "vitest",
    "@vitest/",
    // Not plain `vite`: a project can build with Vite and test with an
    // unmodelled runner, so `vite` alone is not runner evidence (#16962
    // review); Vitest names itself through `vitest`/`@vitest/*`.
    "bun-types",
    "mocha",
    "@types/mocha",
    "ava",
    "cypress",
    "jasmine",
];

/// `scripts.test` command words of runners ripr models.
const RECOGNIZED_RUNNER_COMMANDS: &[&str] = &[
    "jest",
    "jest-cli",
    "vitest",
    "mocha",
    "ava",
    "bun",
    "tape",
    "uvu",
    "ubq",
    "tap",
    "playwright",
    "cypress",
    "jasmine",
];

fn dep_matches(dep: &str, known: &str) -> bool {
    if known.ends_with('/') {
        dep.starts_with(known)
    } else {
        dep == known
    }
}

fn script_words(script: &str) -> impl Iterator<Item = &str> {
    script
        .split(|c: char| c.is_whitespace() || matches!(c, '&' | ';' | '|' | '(' | ')'))
        .filter_map(|word| word.rsplit('/').next())
}

/// Whether the manifest names a runner ripr models, from dependencies or
/// `scripts.test` words, independent of `@types/node` (typings, not a runner).
fn manifest_names_recognized_runner(pkg_json: &str, facts: &ManifestFacts) -> bool {
    let script = facts.test_script.as_deref().unwrap_or("");
    if script.contains("node --test") || script.contains("node:test") {
        return true;
    }
    // The `playwright` executable also runs component tests
    // (`playwright test -c playwright-ct.config.ts`), whose registrations
    // ripr does not read, so beside a component-testing dependency that word
    // does not make the package look recognised.
    let component_testing = facts
        .dep_names
        .iter()
        .any(|dep| dep.starts_with("@playwright/experimental-ct-"));
    if script_words(script).any(|word| {
        RECOGNIZED_RUNNER_COMMANDS.contains(&word) && !(component_testing && word == "playwright")
    }) {
        return true;
    }
    if facts.dep_names.iter().any(|dep| {
        super::admission::models_runner_source(dep)
            || RECOGNIZED_RUNNER_DEPS
                .iter()
                .any(|known| dep_matches(dep, known))
    }) {
        return true;
    }
    detect_framework_signals(pkg_json)
        .into_iter()
        .any(|framework| framework != TsFramework::NodeTest)
}

/// The unmodelled runner a manifest declares, or `None` when it names none or
/// also names a recognised one.
fn unmodelled_runner_in_facts(pkg_json: &str, facts: &ManifestFacts) -> Option<String> {
    if manifest_names_recognized_runner(pkg_json, facts) {
        return None;
    }
    let unmodelled = |name: &str| !super::admission::models_runner_source(name);
    let from_deps = facts.dep_names.iter().find(|dep| {
        UNMODELLED_RUNNER_CANDIDATES.iter().any(|known| {
            known
                .strip_suffix('*')
                .map_or(dep.as_str() == *known, |prefix| dep.starts_with(prefix))
        }) && unmodelled(dep)
    });
    if let Some(dep) = from_deps {
        return Some(dep.clone());
    }
    script_words(facts.test_script.as_deref().unwrap_or(""))
        .find(|word| UNMODELLED_RUNNER_COMMANDS.contains(word) && unmodelled(word))
        .map(str::to_string)
}

/// The name of a test runner this manifest declares that ripr does not
/// recognise, or `None` when it names no such runner or also names a
/// recognised one (Jest, Vitest, Bun, Mocha, Ava, `node --test`, or any runner
/// admission models), whose tests may be the ones that reach the owner
/// (#16962). Fail-closed toward silence: only manifest dependency and
/// `scripts.test` command-word evidence counts.
pub(crate) fn unrecognized_runner_in_manifest(pkg_json: &str) -> Option<String> {
    let facts = parse_manifest_facts(pkg_json)?;
    unmodelled_runner_in_facts(pkg_json, &facts)
}

/// [`unrecognized_runner_in_manifest`] for the nearest `package.json` above
/// `owner_file` (relative to `workspace_root` or absolute). A nearest manifest
/// that names no recognised runner defers to the workspace root manifest and
/// the config-file markers (`jest.config.*`, `vitest.config.*`, bun lockfile)
/// of the package and workspace roots, as a monorepo leaf commonly inherits
/// its runner from the root.
pub(crate) fn unrecognized_runner_for_owner(
    owner_file: &Path,
    workspace_root: &Path,
) -> Option<String> {
    let absolute = if owner_file.is_absolute() {
        owner_file.to_path_buf()
    } else {
        workspace_root.join(owner_file)
    };
    let pkg_root = find_nearest_package_json(absolute.parent()?, workspace_root)?;
    let text = read_config_capped(workspace_root, &pkg_root.join("package.json")).ok()?;
    let runner = unrecognized_runner_in_manifest(&text)?;
    let mut roots = vec![pkg_root.clone()];
    for root in [
        find_workspace_root(&pkg_root, workspace_root),
        Some(workspace_root.to_path_buf()),
    ]
    .into_iter()
    .flatten()
    {
        if !roots.contains(&root) {
            roots.push(root);
        }
    }
    for root in &roots {
        if framework_from_config_files(root).is_some() {
            return None;
        }
        if root != &pkg_root
            && let Ok(root_text) = read_config_capped(workspace_root, &root.join("package.json"))
            && let Some(root_facts) = parse_manifest_facts(&root_text)
            && manifest_names_recognized_runner(&root_text, &root_facts)
        {
            return None;
        }
    }
    Some(runner)
}

/// Parsed view of the `package.json` fields this module consumes.
///
/// Built ONCE from the real manifest via `serde_json` so every downstream
/// detector reads FIELDS, not substrings. This keeps detection honest:
///
/// - a `"test"` key OUTSIDE `scripts` is not the test script;
/// - the word `"workspaces"` inside a string value does not mark a monorepo;
/// - a framework name appearing only inside a free-text value
///   (e.g. `"description": "jest"`) is not dependency evidence.
///
/// `None` when the manifest is not a parseable JSON object — every consumer
/// fails closed in that case (no guessed framework, runner, or workspace).
#[derive(Clone, Debug, PartialEq, Eq)]
struct ManifestFacts {
    /// Lowercased dependency names from `dependencies` + `devDependencies`.
    dep_names: Vec<String>,
    /// Lowercased `scripts.test` command, when present and a string.
    test_script: Option<String>,
    /// The runner and raw text of the script that runs the tests when
    /// `scripts.test` does not start a runner itself (#22857).
    runner_script: Option<(TsFramework, String)>,
    /// Whether a top-level `workspaces` field is an array or object marker.
    declares_workspace: bool,
}

fn parse_manifest_facts(pkg_json: &str) -> Option<ManifestFacts> {
    let value: serde_json::Value = serde_json::from_str(pkg_json).ok()?;
    let object = value.as_object()?;
    let mut dep_names = Vec::new();
    for section in ["dependencies", "devDependencies"] {
        if let Some(deps) = object.get(section).and_then(serde_json::Value::as_object) {
            dep_names.extend(deps.keys().map(|key| key.to_lowercase()));
        }
    }
    let test_script = object
        .get("scripts")
        .and_then(serde_json::Value::as_object)
        .and_then(|scripts| scripts.get("test"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_lowercase);
    let declares_workspace = crate::config::package_json_declares_workspace(&value);
    Some(ManifestFacts {
        dep_names,
        test_script,
        runner_script: runner_script::runner_script(&value),
        declares_workspace,
    })
}

/// Detect the test framework from `package.json` content.
///
/// Priority (first match wins): jest > vitest > bun-types > ava > mocha > vite-plus > @types/node.
///
/// Two complementary signals are checked:
/// 1. `devDependencies` / `dependencies` keys — evidence-backed dep names.
/// 2. `scripts.test` value — first known framework name found in the script
///    command wins (handles composite scripts like `"xo && npm run build && ava"`).
///
/// Dependency signal wins when present; script-name fallback activates only
/// when no dep match is found.  Fail-closed: `None` when neither signal
/// matches a known framework.
fn detect_framework(pkg_json: &str) -> Option<TsFramework> {
    detect_framework_signals(pkg_json).first().copied()
}

/// Push `framework` into `signals` unless an equal signal is already present.
fn push_framework_signal(signals: &mut Vec<TsFramework>, framework: TsFramework) {
    if !signals.contains(&framework) {
        signals.push(framework);
    }
}

/// Detect every DISTINCT framework signal in `package.json`, in priority order.
///
/// Unlike [`detect_framework`] (first match wins), this returns ALL matched
/// frameworks (deduplicated). When two or more signals match — e.g. both
/// `jest` and `vitest` in `devDependencies` — the caller can disclose the
/// ambiguity instead of silently resolving by fixed priority. Fail-closed:
/// empty when the manifest is unparseable or no signal matches.
fn detect_framework_signals(pkg_json: &str) -> Vec<TsFramework> {
    let Some(facts) = parse_manifest_facts(pkg_json) else {
        return Vec::new();
    };
    let has_dep = |name: &str| facts.dep_names.iter().any(|dep| dep == name);
    let mut signals: Vec<TsFramework> = Vec::new();

    // ── Dependency-signal priority (most reliable) ──────────────────────────
    if has_dep("jest") || has_dep("@types/jest") || has_dep("ts-jest") || has_dep("babel-jest") {
        push_framework_signal(&mut signals, TsFramework::Jest);
    }
    if has_dep("vitest") {
        push_framework_signal(&mut signals, TsFramework::Vitest);
    }
    if has_dep("bun-types") {
        push_framework_signal(&mut signals, TsFramework::Bun);
    }
    if has_dep("ava") {
        push_framework_signal(&mut signals, TsFramework::Ava);
    }
    if has_dep("mocha") || has_dep("@types/mocha") {
        push_framework_signal(&mut signals, TsFramework::Mocha);
    }
    // Vite+ builds as well as tests, so another runner in the manifest wins.
    if signals.is_empty() && has_dep("vite-plus") {
        push_framework_signal(&mut signals, TsFramework::VitePlus);
    }
    // A script that runs Vitest or Jest under another name than `test`, for a
    // package whose runner is installed at the workspace root (#22857).
    if signals.is_empty()
        && let Some((framework, _)) = facts.runner_script
    {
        push_framework_signal(&mut signals, framework);
    }
    // `@types/node` is typings, not a runner: nearly every jest/vitest/mocha
    // project carries it, so it counts only when no runner dependency does.
    // Counting it beside `vitest` reported most projects as ambiguous and
    // capped their confidence (#4762).
    if signals.is_empty() && has_dep("@types/node") {
        push_framework_signal(&mut signals, TsFramework::NodeTest);
    }
    if !signals.is_empty() {
        return signals;
    }

    // ── Script-name fallback (handles composite scripts like "xo && ava") ───
    // Only activates when no dep match was found above (fail-closed). All
    // matched words are collected so a composite script mentioning two
    // frameworks (e.g. `"jest && vitest run"`) discloses its ambiguity.
    let Some(test_script) = facts.test_script else {
        return signals;
    };
    // Preserve composite scripts such as "xo && ava", but do not infer a
    // framework from text inside an opaque inline shell program.
    if script_commands(&test_script).is_none_or(|commands| {
        commands
            .iter()
            .any(|words| script_executable(words).is_none())
    }) {
        return signals;
    }
    let script_has_word = |word: &str| -> bool {
        let mut haystack: &str = test_script.as_str();
        while let Some(pos) = haystack.find(word) {
            let before_ok = pos == 0
                || haystack
                    .as_bytes()
                    .get(pos - 1)
                    .is_some_and(|b| !b.is_ascii_alphanumeric() && *b != b'_' && *b != b'-');
            let after = pos + word.len();
            let after_ok = after >= haystack.len()
                || haystack
                    .as_bytes()
                    .get(after)
                    .is_some_and(|b| !b.is_ascii_alphanumeric() && *b != b'_' && *b != b'-');
            if before_ok && after_ok {
                return true;
            }
            haystack = &haystack[pos + 1..];
        }
        false
    };
    if script_has_word("jest") {
        push_framework_signal(&mut signals, TsFramework::Jest);
    }
    if script_has_word("vitest") {
        push_framework_signal(&mut signals, TsFramework::Vitest);
    }
    if script_has_word("ava") {
        push_framework_signal(&mut signals, TsFramework::Ava);
    }
    if script_has_word("mocha") {
        push_framework_signal(&mut signals, TsFramework::Mocha);
    }
    // "node --test" or "node:test" patterns, plus the direct-invocation form
    // `node <test-file>`: the common zero-dependency node:test shape, whose
    // `scripts.test` (e.g. "node test/pricing.test.mjs") contains NEITHER
    // marker, which used to cap such workspaces at unresolved detection even
    // though the suite is real and runnable (#6826). The direct form is only
    // credited when no other framework signal matched and no explicit `bun`
    // script marker exists — it is weaker evidence than an explicit framework
    // invocation (an explicit `bun test` must win over a node bootstrap
    // invocation appearing earlier in a composite script), and never a reason
    // to report an already-detected framework as ambiguous.
    let has_bun_script_marker = test_script.contains("bun test") || test_script.starts_with("bun ");
    if test_script.contains("node --test")
        || test_script.contains("node:test")
        || (signals.is_empty()
            && !has_bun_script_marker
            && node_script_targets_test_file(&test_script))
    {
        push_framework_signal(&mut signals, TsFramework::NodeTest);
    }
    // "bun test" pattern (script-only; dep signal already caught bun-types above)
    if has_bun_script_marker {
        push_framework_signal(&mut signals, TsFramework::Bun);
    }
    signals
}

/// Node CLI options that consume the NEXT token as their value (`node
/// --require tests/bootstrap.js server.js`). A value token is not the entry
/// point, so it must not be judged as one (#7041 review). Options whose value
/// is attached with `=` start with `-` and are skipped by the flag rule.
const NODE_VALUE_CONSUMING_OPTIONS: [&str; 5] = [
    "-r",
    "--require",
    "--import",
    "--loader",
    "--experimental-loader",
];

/// Shell command boundary inside one whitespace-delimited `scripts.test`
/// token stream. Stops a single `node` invocation scan before a chained
/// command reuses `--test` state (#22346).
fn node_script_command_separator(token: &str) -> bool {
    matches!(token, "&&" | "||" | "|" | ";")
}

/// Does the lowercased `scripts.test` value invoke the `node` binary directly
/// on a test file?
///
/// Matches a whitespace-delimited `node` / `node.exe` token whose first
/// positional argument (flag tokens and option-value tokens skipped) names a
/// test file: either a basename carrying a `.test.`/`.spec.` infix before a
/// JS/TS extension, or a path through a conventional test directory (`test`,
/// `tests`, `__tests__`) — for example `node test/pricing.test.mjs` or
/// `node --experimental-strip-types test/foo.ts` (#6826). Every `node`
/// invocation in a composite script is inspected (`node scripts/setup.js &&
/// node test/pricing.test.mjs` resolves), while a node invocation whose entry
/// argument is not test-shaped (`node server.js`,
/// `node scripts/generate-fixtures.js`) stays unmatched, so a plain node
/// script in `scripts.test` is never guessed into a `node:test` framework.
/// `ts-node`/`tsx` are separate binaries and are not credited; this evidence
/// stays fail-closed on the manifest text only.
fn node_script_targets_test_file(test_script: &str) -> bool {
    let mut tokens = test_script.split_whitespace();
    let mut pending_option_value = false;
    while let Some(token) = tokens.next() {
        if token != "node" && token != "node.exe" {
            continue;
        }
        // The first positional argument after the binary is node's entry
        // point. A non-test entry (or no argument at all) does not evidence a
        // node:test suite for THIS invocation, but a composite script may
        // invoke node again, so keep scanning the remaining tokens.
        for arg in tokens.by_ref() {
            if arg.starts_with('-') {
                pending_option_value = NODE_VALUE_CONSUMING_OPTIONS.contains(&arg);
                continue;
            }
            if pending_option_value {
                // This token is the option's value, not the entry point.
                pending_option_value = false;
                continue;
            }
            if script_token_names_test_file(arg) {
                return true;
            }
            break;
        }
    }
    false
}

/// One file a `node` invocation in `scripts.test` names for its test runner.
#[derive(Clone, Debug, PartialEq, Eq)]
struct NodeScriptExplicitTestTarget {
    path: String,
    /// When false, a bare `node --test <path>` verify command would drop
    /// required preload/loader flags from the script.
    bare_runnable: bool,
}

/// Strip one matching pair of outer quotes from a whitespace token; leave
/// opaque shell syntax untouched.
fn node_script_unquote_literal_token(token: &str) -> Option<&str> {
    if token.len() >= 2 {
        if let Some(inner) = token
            .strip_prefix('"')
            .and_then(|stripped| stripped.strip_suffix('"'))
            && !inner.is_empty()
            && !inner.contains('"')
        {
            return Some(inner);
        }
        if let Some(inner) = token
            .strip_prefix('\'')
            .and_then(|stripped| stripped.strip_suffix('\''))
            && !inner.is_empty()
            && !inner.contains('\'')
        {
            return Some(inner);
        }
    }
    (!token.contains(['\'', '"'])).then_some(token)
}

/// Whether a flag token names a Node preload/loader option, including
/// `--import=tsx` / `-r=...` equals forms.
fn node_script_loader_option_token(token: &str) -> bool {
    let flag = token.split_once('=').map_or(token, |(name, _)| name);
    NODE_VALUE_CONSUMING_OPTIONS.contains(&flag)
}

/// Paths to test files that an explicit `node --test <file>` or direct
/// `node <test-file>` invocation in `scripts.test` names. Empty when the
/// script only starts Node's runner without selecting a file (for example
/// bare `node --test`).
#[cfg(test)]
fn node_script_explicit_test_file_paths(test_script: &str) -> Vec<String> {
    node_script_explicit_test_targets(test_script)
        .into_iter()
        .map(|target| target.path)
        .collect()
}

fn node_script_explicit_test_targets(test_script: &str) -> Vec<NodeScriptExplicitTestTarget> {
    let tokens: Vec<&str> = test_script.split_whitespace().collect();
    let mut targets = Vec::new();
    let mut index = 0usize;
    while index < tokens.len() {
        if tokens[index] != "node" && tokens[index] != "node.exe" {
            index += 1;
            continue;
        }
        index += 1;
        let mut pending_option_value = false;
        let mut saw_test_flag = false;
        let mut loader_options_seen = false;
        while index < tokens.len() {
            let arg = tokens[index];
            if arg == "node" || arg == "node.exe" {
                break;
            }
            if node_script_command_separator(arg) {
                index += 1;
                break;
            }
            let (raw_token, ends_command) = match arg.strip_suffix(';') {
                Some("") => {
                    index += 1;
                    break;
                }
                Some(stripped) => (stripped, true),
                None => (arg, false),
            };
            let Some(path_token) = node_script_unquote_literal_token(raw_token) else {
                index += 1;
                if ends_command {
                    break;
                }
                continue;
            };
            if path_token.starts_with('-') {
                if path_token == "--test" {
                    saw_test_flag = true;
                }
                if node_script_loader_option_token(path_token) {
                    loader_options_seen = true;
                }
                pending_option_value = path_token.split_once('=').is_none()
                    && NODE_VALUE_CONSUMING_OPTIONS.contains(&path_token);
                index += 1;
                if ends_command {
                    break;
                }
                continue;
            }
            if pending_option_value {
                pending_option_value = false;
                index += 1;
                if ends_command {
                    break;
                }
                continue;
            }
            if script_token_names_test_file(path_token)
                || saw_test_flag && node_script_plain_js_ts_path(path_token)
            {
                targets.push(NodeScriptExplicitTestTarget {
                    path: path_token.to_string(),
                    bare_runnable: !loader_options_seen,
                });
                if !saw_test_flag {
                    index += 1;
                    break;
                }
            } else if !saw_test_flag {
                index += 1;
                break;
            }
            index += 1;
            if ends_command {
                break;
            }
        }
    }
    targets
}

/// Plain relative path to a JS/TS file (no shell metacharacters).
fn node_script_plain_js_ts_path(token: &str) -> bool {
    const JS_TS_EXTENSIONS: [&str; 8] =
        [".js", ".mjs", ".cjs", ".ts", ".mts", ".cts", ".jsx", ".tsx"];
    let is_plain_path = !token.is_empty()
        && token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '/' | '-' | '_'));
    is_plain_path && JS_TS_EXTENSIONS.iter().any(|ext| token.ends_with(ext))
}

/// Package-relative normalized path for comparing a test file to script tokens.
fn package_relative_normalized_path(
    discovery: &PackageDiscovery,
    test_file: &Path,
) -> Option<String> {
    let pkg_root = discovery.package_root.as_deref()?;
    let rel = test_file.strip_prefix(pkg_root).unwrap_or(test_file);
    Some(super::paths::normalized_path(rel))
}

/// Conservative shape check for a `scripts.test` token that may name a test
/// file: only plain relative/absolute POSIX-style paths (no shell syntax,
/// quotes, or globs) with a JS/TS extension qualify, and the file must carry a
/// `.test.`/`.spec.` basename infix or live under a conventional test
/// directory (`test`, `tests`, `__tests__`).
fn script_token_names_test_file(token: &str) -> bool {
    const JS_TS_EXTENSIONS: [&str; 8] =
        [".js", ".mjs", ".cjs", ".ts", ".mts", ".cts", ".jsx", ".tsx"];
    let is_plain_path = !token.is_empty()
        && token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '/' | '-' | '_'));
    if !is_plain_path {
        return false;
    }
    let file_name = token.rsplit('/').next().unwrap_or(token);
    if !JS_TS_EXTENSIONS.iter().any(|ext| file_name.ends_with(ext)) {
        return false;
    }
    if file_name.contains(".test.") || file_name.contains(".spec.") {
        return true;
    }
    token
        .split('/')
        .any(|segment| matches!(segment, "test" | "tests" | "__tests__"))
}

/// Detect the runner from `scripts.test` in `package.json`.
fn detect_runner_from_scripts(pkg_json: &str) -> Option<TsRunner> {
    let facts = parse_manifest_facts(pkg_json)?;
    let script = facts.test_script?;

    if script.contains("bun ") || script.starts_with("bun") {
        return Some(TsRunner::Bun);
    }
    if script.contains("vitest") || script.contains("jest") {
        // Runner inferred from script framework invocation; defer to lockfile
        // for the package manager.
        return None;
    }
    if script.contains("pnpm ") {
        return Some(TsRunner::Pnpm);
    }
    if script.contains("yarn ") {
        return Some(TsRunner::Yarn);
    }
    None
}

/// Detect the runner from lockfile presence.  Checked at both `workspace_root`
/// and `pkg_root` (lockfile may live at the monorepo root only).
fn detect_runner_from_lockfile(workspace_root: &Path, pkg_root: &Path) -> Option<TsRunner> {
    let dirs = [workspace_root, pkg_root];
    for dir in dirs {
        if dir.join("bun.lock").is_file() || dir.join("bun.lockb").is_file() {
            return Some(TsRunner::Bun);
        }
        if dir.join("pnpm-lock.yaml").is_file() {
            return Some(TsRunner::Pnpm);
        }
        if dir.join("yarn.lock").is_file() {
            return Some(TsRunner::Yarn);
        }
        if dir.join("package-lock.json").is_file() {
            return Some(TsRunner::Npm);
        }
    }
    None
}

/// Field check: does the parsed `package.json` object carry a top-level
/// array or object `workspaces` marker? Uses the serde parse (see [`parse_manifest_facts`]) so
/// the word `"workspaces"` inside an unrelated string value does NOT mark a
/// monorepo root. Fail-closed: `false` for unparseable manifests.
fn json_declares_workspace(pkg_json: &str) -> bool {
    parse_manifest_facts(pkg_json).is_some_and(|facts| facts.declares_workspace)
}

// ─── Verify-route ownership ───────────────────────────────────────────────────

/// Which package names the verify route for a related test (#17529).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VerifyRoute {
    /// The changed file's own package names the route.
    ChangedPackage,
    /// The related test's own package names the route.
    TestPackage,
    /// No package names a runnable route for the related test.
    NoRoute,
}

/// The terms of the verify-route rule.
///
/// Production applies every term. A removal control switches one term off
/// alone and observes exactly the rows that term governs, so each term is
/// load-bearing rather than decorative (#17529).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RouteTerms {
    /// A framework in the related test's own manifest dependencies counts as
    /// that package's tooling.
    pub(crate) manifest_tooling: bool,
    /// A framework in the related test's own config files counts as that
    /// package's tooling.
    pub(crate) config_tooling: bool,
    /// A `scripts.test` that can take the file argument counts as that
    /// package's tooling.
    pub(crate) script_tooling: bool,
    /// The changed file's package keeps the route while the related test is
    /// inside its root.
    pub(crate) containment: bool,
}

impl RouteTerms {
    /// Every term of the rule, as production applies it.
    pub(crate) const ALL: RouteTerms = RouteTerms {
        manifest_tooling: true,
        config_tooling: true,
        script_tooling: true,
        containment: true,
    };
}

/// Decide which package names the verify route for `test_file` (#17529).
pub(crate) fn verify_route(
    changed: &PackageDiscovery,
    test_package: &PackageDiscovery,
    test_file: &Path,
    root: &Path,
) -> VerifyRoute {
    verify_route_with_terms(changed, test_package, test_file, root, RouteTerms::ALL)
}

/// [`verify_route`] with the rule's terms spelled out, so a removal control
/// can switch one term off alone.
///
/// The related test's package names the route when it names tooling of its
/// own: a framework in its manifest or in its own config files, or a
/// `scripts.test` that can take the file argument. Otherwise the changed
/// file's package keeps the route while the related test is inside its root,
/// so a nested package with only a bare manifest does not take the route away
/// from the package that collects its test. A related test in a package that
/// stands alone and names no tooling keeps its own facts and names no
/// command: the changed file's package is not its working directory, and a
/// path relative to that package does not exist there.
pub(crate) fn verify_route_with_terms(
    changed: &PackageDiscovery,
    test_package: &PackageDiscovery,
    test_file: &Path,
    root: &Path,
    terms: RouteTerms,
) -> VerifyRoute {
    // The related test lives in the changed file's own package: the same
    // route, unchanged.
    if test_package.package_root == changed.package_root {
        return VerifyRoute::ChangedPackage;
    }
    // Without a manifest above the related test, retain the changed
    // package's facts (#17529). The file argument check below still
    // withholds a command from a package that does not contain the test.
    if test_package.package_root.is_none() {
        return VerifyRoute::ChangedPackage;
    }
    // The related test's package can run the file itself.
    let own_tooling = (terms.manifest_tooling && test_package.own_manifest_framework.is_some())
        || (terms.config_tooling && test_package.own_config_framework.is_some())
        || (terms.script_tooling && test_package.own_test_script_runs_file);
    if own_tooling {
        return VerifyRoute::TestPackage;
    }
    match changed.package_root.as_deref() {
        // The related test is inside the changed file's package root: the
        // enclosing package collects it and keeps the route.
        Some(changed_root)
            if terms.containment && path_is_inside(test_file, changed_root, root) =>
        {
            VerifyRoute::ChangedPackage
        }
        // The related test's package stands alone and names no tooling: it
        // keeps its own facts and names no command.
        _ => VerifyRoute::NoRoute,
    }
}

/// Is `file` inside `package_root`? Both are resolved against `root`. The
/// workspace-root package (`.`) encloses every path under it, so the
/// containment check compares resolved paths instead of raw prefixes
/// (`Path::new("child").starts_with(".")` is false).
fn path_is_inside(file: &Path, package_root: &Path, root: &Path) -> bool {
    let owner = if package_root.is_absolute() {
        package_root.to_path_buf()
    } else if package_root.as_os_str().is_empty() || package_root == Path::new(".") {
        root.to_path_buf()
    } else {
        root.join(package_root)
    };
    let file = if file.is_absolute() {
        file.to_path_buf()
    } else {
        root.join(file)
    };
    file.starts_with(owner)
}

// ─── Verify-command inference ─────────────────────────────────────────────────

/// Infer an evidence-backed verify command for `test_file` using the
/// `PackageDiscovery` facts already resolved for the same package.
///
/// Command mapping (framework takes priority over runner):
/// ```text
/// framework Bun      -> bun test <file>
/// framework Vitest   -> <launch> vitest run <file>
/// framework VitePlus -> <launch> vp test run <file>
/// framework Jest     -> <launch> jest --coverage=false <file>
/// framework Ava      -> <launch> ava <file>
/// framework Mocha    -> <launch> mocha <file>
/// framework NodeTest -> node --test <file>
/// (no framework) runner Bun  -> bun test <file>
/// (no framework) runner Npm  -> npm test -- <file>   (never when scripts.test rejects a file argument)
/// (no framework) runner Pnpm -> pnpm test -- <file>
/// (no framework) runner Yarn -> yarn test <file>
/// ```
///
/// `<launch>` is the package runner's local-binary launcher, because a
/// devDependency binary lives in `node_modules/.bin`, which is not on `PATH`
/// (a bare `vitest run <file>` fails with "command not found"):
/// ```text
/// runner Npm or unresolved -> npx --no-install
/// runner Pnpm              -> pnpm exec
/// runner Yarn              -> yarn
/// runner Bun               -> bun run
/// ```
///
/// Every launcher resolves only the package's installed binary. A launcher that
/// can fetch a missing package (`npx` without `--no-install`, `bunx`) would run
/// a registry version instead of the locked one when dependencies are not
/// installed, and a non-interactive shell skips npx's install prompt.
///
/// `<file>` is the test file path normalized (`\` → `/`) and expressed
/// relative to `package_root` so the command is runnable from there.
/// For Jest, `--runTestsByPath` precedes a path that reads differently as a
/// pattern (#20657).
///
/// Fail-closed: when neither a framework nor a runner resolves, returns
/// `None`. The caller emits `typescript_test_runner_unresolved` only in
/// that unknown-runner case; it does not reuse the name when a runner is
/// known but no related test exists to target (#7646).
pub(crate) fn verify_command_for_discovery(
    discovery: &PackageDiscovery,
    test_file: &Path,
) -> Option<String> {
    verify_command_for_discovery_on(discovery, test_file, cfg!(windows))
}

/// Pure host-parameterised core of [`verify_command_for_discovery`], so both
/// hosts' file-argument quoting is testable on any machine.
fn verify_command_for_discovery_on(
    discovery: &PackageDiscovery,
    test_file: &Path,
    windows: bool,
) -> Option<String> {
    let node_test = discovery.framework_hint == Some(TsFramework::NodeTest);
    let file_str = package_relative_file_arg(discovery, test_file, windows, node_test)?;

    // Framework takes priority over runner.
    let cmd = match discovery.framework_hint {
        Some(TsFramework::Bun) => format!("bun test {file_str}"),
        Some(TsFramework::Vitest) => {
            let launch = local_binary_launcher(discovery.runner_hint);
            format!("{launch} vitest run {file_str}")
        }
        Some(TsFramework::VitePlus) => {
            let launch = local_binary_launcher(discovery.runner_hint);
            format!("{launch} vp test run {file_str}")
        }
        Some(TsFramework::Jest) => {
            // A single-file run cannot meet a global `coverageThreshold`, so
            // with `collectCoverage: true` Jest exits 1 after every test
            // passes. `--coverage=false` overrides it from any config form
            // (#17346).
            let launch = local_binary_launcher(discovery.runner_hint);
            // Jest reads a positional argument as a regular expression, so a
            // route directory such as `pages/[id]` or `app/(auth)` selects
            // another file or none. `--runTestsByPath` takes it literally
            // (#20657).
            let by_path = if jest_pattern_misreads_path(&file_str) {
                " --runTestsByPath"
            } else {
                ""
            };
            format!("{launch} jest --coverage=false{by_path} {file_str}")
        }
        Some(TsFramework::NodeTest) => {
            if node_test_cannot_load(test_file) {
                return None;
            }
            format!("node --test {file_str}")
        }
        Some(TsFramework::Ava) => {
            let launch = local_binary_launcher(discovery.runner_hint);
            format!("{launch} ava {file_str}")
        }
        Some(TsFramework::Mocha) => {
            let launch = local_binary_launcher(discovery.runner_hint);
            format!("{launch} mocha {file_str}")
        }
        None => {
            // No framework resolved: use runner fallback. `<pm> test` runs
            // `scripts.test`, so it is only a verify command when that script
            // is not npm's `npm init` placeholder (which always fails) and
            // hands the file to one runner (#15624).
            if discovery.test_script_rejects_file_arg
                && !matches!(discovery.runner_hint, Some(TsRunner::Bun))
            {
                return None;
            }
            match discovery.runner_hint {
                Some(TsRunner::Bun) => format!("bun test {file_str}"),
                Some(TsRunner::Npm) => format!("npm test -- {file_str}"),
                Some(TsRunner::Pnpm) => format!("pnpm test -- {file_str}"),
                Some(TsRunner::Yarn) => format!("yarn test {file_str}"),
                // Fail-closed: no evidence → no command.
                None => return None,
            }
        }
    };
    script_config::with_script_config(cmd, discovery, test_file, windows)
}

/// [`verify_command_for_discovery`] with the Node registration evidence for
/// the selected test or, for readiness, its file. When no framework
/// resolved from the manifest and `scripts.test` cannot take the file
/// (dispatcher, chain, build tool), a test registered through `node:test`
/// verifies with `node --test <file>` (#15624). A `scripts.test` that can run
/// the file keeps the package route: it may load a harness (`node
/// suite.mjs`) that a bare `node --test` would skip.
pub(crate) fn verify_command_for_test_file(
    discovery: &PackageDiscovery,
    test_file: &Path,
    mut registered_with_node: impl FnMut() -> bool,
) -> Option<String> {
    if discovery.framework_hint.is_none()
        && discovery.test_script_rejects_file_arg
        && registered_with_node()
    {
        if node_test_cannot_load(test_file) {
            return None;
        }
        let file_str = package_relative_file_arg(discovery, test_file, cfg!(windows), true)?;
        return Some(format!("node --test {file_str}"));
    }
    if let Some(script) = vitest_owned_test_script(discovery) {
        let explicit_targets = node_script_explicit_test_targets(script);
        if !explicit_targets.is_empty() && registered_with_node() {
            let target = package_relative_normalized_path(discovery, test_file)?;
            let selected = explicit_targets
                .iter()
                .find(|entry| super::paths::normalized_path_eq(Path::new(&entry.path), &target));
            if let Some(entry) = selected {
                if !entry.bare_runnable || node_test_cannot_load(test_file) {
                    return None;
                }
                let file_str =
                    package_relative_file_arg(discovery, test_file, cfg!(windows), true)?;
                return Some(format!("node --test {file_str}"));
            }
            if discovery
                .framework_hint
                .is_some_and(|fw| fw != TsFramework::NodeTest)
            {
                return None;
            }
        } else if registered_with_node()
            && discovery
                .framework_hint
                .is_some_and(|fw| fw != TsFramework::NodeTest)
        {
            // #22346: bare `node --test` or glob positionals that select this
            // file, while Vitest remains the dependency-backed framework hint.
            if let Some(in_package) = package_relative_normalized_path(discovery, test_file) {
                match super::node_test_selection::readable_node_test_script_selects(
                    &in_package,
                    script,
                ) {
                    Some(true) => {
                        if node_test_cannot_load(test_file) {
                            return None;
                        }
                        let file_str =
                            package_relative_file_arg(discovery, test_file, cfg!(windows), true)?;
                        return Some(format!("node --test {file_str}"));
                    }
                    Some(false) => return None,
                    None => {}
                }
            }
        }
    }
    verify_command_for_discovery(discovery, test_file)
}

/// Limitation code for a `node:test` file that ripr cannot confirm a bare
/// `node --test` loads, by its extension (#17346). The code keeps its
/// published name; the reason text states the narrower fact.
pub(crate) const NODE_TEST_EXTENSION_UNLOADABLE: &str = "node_test_extension_unloadable";

/// Whether ripr withholds `node --test <file>` for `test_file` by its
/// extension (#17346). Node strips types from `.ts`, `.mts` and `.cts` (22.18+
/// and 23.6+ by default), but it has no loader for JSX or `.tsx`: in an ES
/// module package `.tsx` and `.jsx` fail with `ERR_UNKNOWN_FILE_EXTENSION`,
/// and JSX or TypeScript syntax fails anywhere. A CommonJS `.jsx` with plain
/// JavaScript does run (Node 22 and 24, measured on #18576), but ripr reads
/// neither the package mode nor the syntax here, so it fails closed: a
/// missing verify command is a gap, a wrong one is a false repair signal.
/// Such a file usually runs through a loader (`--import tsx`) that the bare
/// command does not name.
pub(crate) fn node_test_cannot_load(test_file: &Path) -> bool {
    test_file
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("tsx") || extension.eq_ignore_ascii_case("jsx")
        })
}

/// Whether the verify command for `test_file` is withheld only because
/// ripr withholds `node --test` by its extension, with `node:test` the
/// resolved framework. The registration fallback of
/// [`verify_command_for_test_file`] reads only `.js`, `.mjs` and `.cjs`
/// files, so this extension never blocks it.
pub(crate) fn node_test_extension_blocks_verify(
    discovery: &PackageDiscovery,
    test_file: &Path,
) -> bool {
    node_test_cannot_load(test_file) && discovery.framework_hint == Some(TsFramework::NodeTest)
}

/// Whether Jest's `testPathPattern` reading of `path` differs from the literal
/// path. `.` is left out: as a pattern it still matches the file itself, so
/// ordinary paths keep the plain command.
fn jest_pattern_misreads_path(path: &str) -> bool {
    path.contains(['(', ')', '[', ']', '{', '}', '+', '*', '?', '^', '$', '|'])
}

/// The test file's path relative to the package root, quoted for the host
/// shell, so the command is runnable from there. `None` without a package root
/// (there is no runnable CWD), or when a Windows host cannot quote the path.
///
/// Quoting is [`crate::domain::shell_quote_file_arg_for_host`], the Python
/// verify routes' owner: a hostile file name such as `x$(evil-cmd|sh).test.ts`
/// must not become a copy-paste code-execution vector. A non-Windows host
/// single-quotes it. A Windows host double-quotes it, because cmd.exe passes
/// `'` through to the runner (#20657), and names no command for a path
/// holding `$`, a backtick, `%` or a typographic double quote.
fn package_relative_file_arg(
    discovery: &PackageDiscovery,
    test_file: &Path,
    windows: bool,
    node_test: bool,
) -> Option<String> {
    let pkg_root = discovery.package_root.as_deref()?;
    // A test with no manifest can inherit a sibling source package's
    // runner. Only the workspace root can use the workspace-relative
    // path unchanged. Check the path independently of runner detection.
    let rel_file = match test_file.strip_prefix(pkg_root) {
        Ok(relative) => relative,
        Err(_) if pkg_root == Path::new(".") => test_file,
        Err(_) => return None,
    };
    // Normalize separators: CRITICAL for Windows-blessed goldens to pass
    // Linux CI.
    let relative = normalized_path(rel_file);
    if node_test && !super::node_test_selection::runnable_path(&relative) {
        return None;
    }
    crate::domain::shell_quote_file_arg_for_host(&relative, windows)
}

/// The package runner's launcher for a binary installed in the package's
/// `node_modules/.bin`, never one that downloads a missing package. `npx` is
/// npm's default and the fallback when no runner resolves; `--no-install`
/// makes it fail instead of fetching (npm 7+ reads it as `--no`). `pnpm exec`,
/// `yarn <bin>` (classic and Berry) and `bun run <bin>` only run local binaries.
fn local_binary_launcher(runner: Option<TsRunner>) -> &'static str {
    match runner {
        Some(TsRunner::Npm) | None => "npx --no-install",
        Some(TsRunner::Pnpm) => "pnpm exec",
        Some(TsRunner::Yarn) => "yarn",
        Some(TsRunner::Bun) => "bun run",
    }
}

/// Convert an absolute path back to a path relative to `base`.  If the
/// conversion fails (e.g. cross-drive on Windows), keep the absolute path.
fn to_relative(path: &Path, base: &Path) -> PathBuf {
    path.strip_prefix(base)
        .map(|p| {
            if p == Path::new("") {
                PathBuf::from(".")
            } else {
                p.to_path_buf()
            }
        })
        .unwrap_or_else(|_| path.to_path_buf())
}

// ─── Tests ────────────────────────────────────────────────────────────────────

mod runner_script;
mod script_config;

#[cfg(test)]
mod tests;
