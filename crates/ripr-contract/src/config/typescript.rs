//! TypeScript/JavaScript path authorities for the preview adapter (#3743).
//!
//! One table owns the directories the diff loop must not count and the
//! workspace walk must not index. Python splits those decisions because repo
//! discovery keeps walking `vendor` so those files can be counted as an
//! excluded role. TypeScript preview has no excluded-role ledger and only the
//! diff-mode fact index, so the walk prunes every directory the diff loop
//! refuses, including `vendor`. A vendored, built, or generated tree therefore
//! contributes neither findings nor denominator counts.

use std::path::Path;

/// Directory components excluded from TypeScript/JavaScript diff analysis
/// and from the preview workspace walk (#3743):
///
/// - repository and tooling state: `.git`, `target`, `node_modules`,
///   `.ripr`, `.direnv`;
/// - build and coverage output: `dist`, `build`, `out`, `coverage`;
/// - toolchain caches and generated sites: `.next`, `.cache`;
/// - vendored third-party trees: `vendor`;
/// - generated-output directories: `__generated__`;
/// - Jest snapshot output: `__snapshots__` (never TypeScript/JavaScript
///   sources; #11984 item 2).
///
/// Matching is an exact component comparison, not a substring, so
/// `src/build.ts` and `src/vendor.ts` stay ordinary source. Compiler
/// reference-output trees (`baselines/reference`, `baselines/local`) are
/// path-shaped and live beside this table: a bare `baselines` name is too
/// broad to add here.
pub const TYPESCRIPT_EXCLUDED_DIRS: &[&str] = &[
    ".git",
    "target",
    "node_modules",
    ".ripr",
    ".direnv",
    "dist",
    "build",
    "out",
    "coverage",
    ".next",
    ".cache",
    "vendor",
    "__generated__",
    "__snapshots__",
];

/// Consecutive directory components that name TypeScript compiler
/// reference-output trees (#11984 item 2). A bare `baselines` name is too
/// broad (a real source directory can use that name); only these children
/// are pruned. `__snapshots__` is a name-table entry instead: Jest snapshot
/// directories never hold TS/JS sources.
const TYPESCRIPT_REFERENCE_OUTPUT_DIR_PAIRS: &[(&str, &str)] =
    &[("baselines", "reference"), ("baselines", "local")];

/// Whether `path` contains a consecutive `parent/child` directory pair.
///
/// A component that cannot be read as UTF-8 is skipped (fail-open), matching
/// [`is_detectable_excluded_typescript_path`]. Non-normal components reset
/// the pair so `baselines/./reference` is not treated as the compiler tree.
fn path_has_consecutive_dir_pair(path: &Path, parent: &str, child: &str) -> bool {
    let mut previous: Option<&str> = None;
    for component in path.components() {
        let std::path::Component::Normal(part) = component else {
            previous = None;
            continue;
        };
        let Some(name) = part.to_str() else {
            previous = None;
            continue;
        };
        if previous == Some(parent) && name == child {
            return true;
        }
        previous = Some(name);
    }
    false
}

/// Whether a changed TypeScript/JavaScript file sits under a directory named
/// exactly `docs` (a documentation-site package such as `packages/docs`).
///
/// Diff analysis only (#13088): a docs site's components and link lists are not
/// product behavior a unit test would pin, and leading `ripr check` with them
/// teaches users to ignore it. The workspace walk deliberately keeps indexing
/// `docs/`, because libraries keep markdown, examples and tests there. A real
/// library under `docs/` opts back in with `[languages.typescript]
/// handwritten_files`; `docs-core`, `src/docs.ts` and other near-misses stay
/// ordinary source.
pub fn is_typescript_docs_site_path(path: &Path) -> bool {
    path.components()
        .any(|component| component.as_os_str().to_str() == Some("docs"))
}

/// Tools whose `<tool>.config.<ext>` file (and suffixed variants such as
/// `vitest.config.e2e.ts`) configures a build, lint, format or test-runner
/// process rather than shipping product behavior.
const TYPESCRIPT_TOOL_CONFIG_STEMS: &[&str] = &[
    "astro",
    "ava",
    "babel",
    "commitlint",
    "cypress",
    "eslint",
    "jest",
    "lint-staged",
    "next",
    "nuxt",
    "playwright",
    "postcss",
    "prettier",
    "rolldown",
    "rollup",
    "rsbuild",
    "rspack",
    "stylelint",
    "svelte",
    "tailwind",
    "tsdown",
    "tsup",
    "vite",
    "vitest",
    "webpack",
];

/// Tool config names that do not follow `<tool>.config.<ext>`: the
/// `<tool>.conf.<ext>` runners, Vitest workspace files and script-form rc
/// files. Each is matched as a whole-name prefix ending at a `.`.
const TYPESCRIPT_TOOL_CONFIG_NAME_PREFIXES: &[&str] = &[
    ".babelrc.",
    ".eslintrc.",
    ".mocharc.",
    ".prettierrc.",
    "karma.conf.",
    "vitest.workspace.",
    "wdio.conf.",
];

/// Whether a UTF-8 file name is a known tool configuration script.
///
/// `jest.config.ts`, `vitest.config.e2e.mts`, `.eslintrc.cjs` and
/// `karma.conf.js` match. `config.ts`, `app.config.ts`, `jest.configuration.ts`,
/// `jest.setup.ts` and `myjest.config.ts` are near-misses and stay ordinary
/// source: only a listed tool name, as the whole stem before `.config.`, is a
/// tool config.
pub fn is_typescript_tool_config_name(name: &str) -> bool {
    TYPESCRIPT_TOOL_CONFIG_STEMS.iter().any(|stem| {
        name.strip_prefix(stem)
            .is_some_and(|rest| rest.starts_with(".config."))
    }) || TYPESCRIPT_TOOL_CONFIG_NAME_PREFIXES
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

/// Whether a changed TypeScript/JavaScript file is a tool configuration
/// script (#15947).
///
/// A runner or bundler loads such a file; no test imports it, so a changed
/// field of `jest.config.ts` would otherwise read as product code with no
/// test path. Like the docs-site rule this refuses the file as a finding
/// subject only: the workspace walk keeps reading it, because alias and
/// runner detection consume its text. A config that carries real, tested
/// logic opts back in with `[languages.typescript] handwritten_files`.
pub fn is_typescript_tool_config_path(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(is_typescript_tool_config_name)
}

/// Whether a TypeScript/JavaScript file is refused as a finding subject while
/// staying in the workspace walk: a docs-site file or a tool configuration
/// script. The diff loop, the pipeline's admitted-diff measure and repo-mode
/// selection share this one answer; each applies the `handwritten_files`
/// opt-in itself.
pub fn is_typescript_non_product_path(path: &Path) -> bool {
    is_typescript_docs_site_path(path) || is_typescript_tool_config_path(path)
}

/// Path-shaped TypeScript compiler reference-output trees.
fn is_typescript_reference_output_path(path: &Path) -> bool {
    TYPESCRIPT_REFERENCE_OUTPUT_DIR_PAIRS
        .iter()
        .any(|(parent, child)| path_has_consecutive_dir_pair(path, parent, child))
}

/// Whether a directory component is excluded from every TypeScript preview
/// surface: diff counting, finding generation, and workspace indexing.
pub fn is_typescript_excluded_dir_everywhere(name: &str) -> bool {
    TYPESCRIPT_EXCLUDED_DIRS.contains(&name)
}

/// Whether a directory component is pruned from the TypeScript preview
/// workspace walk.
///
/// This is the same set as [`is_typescript_excluded_dir_everywhere`], on
/// purpose. Python repo discovery keeps walking `vendor` so the files can be
/// recorded as an excluded role. This adapter has no such ledger, and indexing
/// those trees would only feed untrusted files into owner and test extraction.
/// Compiled only with the adapter or for tests: nothing outside the
/// feature-gated discovery walk and this module's tests calls it.
#[cfg(any(feature = "lang-typescript", test))]
pub fn is_typescript_dir_pruned_from_discovery(name: &str) -> bool {
    is_typescript_excluded_dir_everywhere(name)
}

/// Path-level form of [`is_typescript_excluded_dir_everywhere`], plus the
/// path-shaped reference-output trees (`baselines/reference`,
/// `baselines/local`).
///
/// A component that cannot be read as UTF-8 is never compared against the
/// UTF-8 table and is therefore not excluded by this predicate. The same
/// helper feeds the workspace walk prune and the diff loop's pre-count
/// refusal, so a pruned tree is also named by the existing
/// generated/excluded-path limitation when a changed file sits under it.
pub fn is_detectable_excluded_typescript_path(path: &Path) -> bool {
    path.components().any(|component| {
        component
            .as_os_str()
            .to_str()
            .is_some_and(is_typescript_excluded_dir_everywhere)
    }) || is_typescript_reference_output_path(path)
}

/// Whether an exact normalized repository-relative declaration admits this
/// path past the built-in excluded-directory conventions (#7386).
///
/// Declarations are stored strings: `[languages.typescript]
/// handwritten_files` entries, exact paths only, no globs, parse-time
/// `/`-normalized. The candidate side uses the shared separator rule
/// (`path_identity_key_on(path, cfg!(windows), false)`): `\` is a separator
/// only on Windows, and matching does not case-fold, so exact-entry
/// semantics stay. A non-UTF-8 candidate is never admitted.
pub fn is_declared_handwritten_typescript_path(declared: &[String], path: &Path) -> bool {
    let normalized = crate::path_identity::path_identity_key_on(path, cfg!(windows), false);
    declared.iter().any(|entry| entry == &normalized)
}

/// Whether any declared hand-written TypeScript/JavaScript path lives under
/// `dir`.
///
/// `dir` is a repository-relative candidate path. Declarations are stored
/// strings (parse-time `/`-normalized); the candidate side uses the shared
/// separator rule (`path_identity_key_on(dir, cfg!(windows), false)`), not
/// ad hoc `\` rewriting. The workspace walk consults this before pruning an
/// excluded-name directory: a declared hand-written file keeps its ancestor
/// directories reachable so the file can be read and indexed (#7386). Only
/// the feature-gated discovery walk calls it.
#[cfg(any(feature = "lang-typescript", test))]
pub fn declared_typescript_handwritten_under(declared: &[String], dir: &Path) -> bool {
    let mut prefix = crate::path_identity::path_identity_key_on(dir, cfg!(windows), false);
    if !prefix.is_empty() && !prefix.ends_with('/') {
        prefix.push('/');
    }
    declared.iter().any(|entry| entry.starts_with(&prefix))
}

/// Whether a UTF-8 file name is a generated TypeScript/JavaScript artifact.
///
/// The families are `*.generated.*` (`cart.generated.ts`,
/// `types.generated.d.ts`) and minified bundles (`app.min.js`,
/// `vendor.min.mjs`, `lib.min.cjs`), which web apps check in under
/// `public/`, `static/` or `assets/`. `generated.ts`, `regenerated.ts`,
/// `min.js` and `admin.js` are near-misses and stay ordinary source.
pub fn is_detectable_generated_typescript_name(name: &str) -> bool {
    name.contains(".generated.")
        || [".min.js", ".min.mjs", ".min.cjs"]
            .iter()
            .any(|suffix| name.len() > suffix.len() && name.ends_with(suffix))
}

/// Path form of [`is_detectable_generated_typescript_name`].
///
/// A non-UTF-8 file name can never match the UTF-8 `.generated.` family.
pub fn is_detectable_generated_typescript_path(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(is_detectable_generated_typescript_name)
}

/// Root project-marker files that select the TypeScript preview adapter when
/// no `ripr.toml` exists. `package.json` is deliberately not a marker on its own
/// (see `detect_javascript_led_root` for the JavaScript-led exception): Rust
/// and Python repositories routinely carry one for docs or tooling, and it
/// does not say the repository's own tests run under a TS/JS runner.
///
/// The detection surface (this constant through
/// `dir_contains_typescript_source` below) compiles only with the adapter or
/// for tests: without `lang-typescript` the inert `typescript_absent` forms
/// in `config.rs` keep no-config detection from ever selecting the adapter,
/// so the real functions would be dead code in a rust-only build. The
/// exclusion authorities above stay real in every lane (#10730).
#[cfg(any(feature = "lang-typescript", test))]
pub const TYPESCRIPT_PROJECT_MARKERS: &[&str] = &[
    "tsconfig.json",
    "jsconfig.json",
    // A Deno project runs TypeScript natively and often has no `package.json`
    // or `tsconfig.json` (#15623).
    "deno.json",
    "deno.jsonc",
];
/// Root directories that no-config detection searches for TypeScript
/// source.
#[cfg(any(feature = "lang-typescript", test))]
pub const TYPESCRIPT_SOURCE_DIR_MARKERS: &[&str] = &["src", "tests"];

/// No-config project detection, mirroring `detect_python_project`: a root
/// marker file, or detectable TypeScript source below root `src`/`tests`.
#[cfg(any(feature = "lang-typescript", test))]
pub fn detect_typescript_project(root: &Path) -> bool {
    detect_typescript_package_root(root, false)
        || detect_nested_typescript_package(root)
        || detect_javascript_led_root(root)
}

/// A package-led root (#11336): `package.json` at the root plus JavaScript or
/// TypeScript source (not tooling config files) at the root or under
/// `src`/`test`/`tests` (beside a `Cargo.toml`, only the root and `src`: Rust
/// `tests/` hold integration tests and fixtures, #11418). A Cargo or Python
/// project at the same root does not exclude it: a polyglot repository whose JS/TS changes were reported as
/// "not analyzed" is the case this exists for. `package.json` alone stays a
/// non-marker (#10941), as does JavaScript with no manifest.
#[cfg(any(feature = "lang-typescript", test))]
pub fn detect_javascript_led_root(root: &Path) -> bool {
    JAVASCRIPT_LED_MANIFESTS
        .iter()
        .any(|manifest| root.join(manifest).is_file())
        && (dir_has_package_source_file(root) || {
            let has_cargo_toml = root.join("Cargo.toml").is_file();
            JAVASCRIPT_LED_SOURCE_DIRS
                .iter()
                // Beside a Rust crate, `test`/`tests` hold Rust integration
                // tests and fixtures, so JavaScript there is not the
                // project's own source (#11418).
                .filter(|dir| !(has_cargo_toml && **dir != "src"))
                .any(|dir| dir_contains_package_source(&root.join(dir)))
        })
}

/// Root manifest and source directories that `detect_javascript_led_root`
/// reads, shared with the LSP watcher classification and the seam-cache
/// identity so they cannot drift from the detector.
#[cfg(any(feature = "lang-typescript", test))]
pub const JAVASCRIPT_LED_MANIFESTS: &[&str] = &["package.json"];
/// Source directories that `detect_javascript_led_root` reads below a
/// package-led root. Beside a `Cargo.toml`, only `src` counts.
#[cfg(any(feature = "lang-typescript", test))]
pub const JAVASCRIPT_LED_SOURCE_DIRS: &[&str] = &["src", "test", "tests"];

/// Canonical root manifest name for a candidate name (host path rule).
#[cfg(any(feature = "lang-typescript", test))]
pub fn javascript_led_manifest_name(name: &str) -> Option<&'static str> {
    canonical_marker_name(JAVASCRIPT_LED_MANIFESTS, name)
}

/// Canonical root source-directory marker (`src`, `test` or `tests`) for a
/// path component, with the same host path rule as the TypeScript and Python
/// marker names. The detector resolves these directories through the
/// filesystem (`root.join(dir)`), so on a case-insensitive host a
/// differently-cased spelling (`Test`, `Src`) detects the same source the
/// watcher must classify (#11419).
#[cfg(any(feature = "lang-typescript", test))]
pub fn javascript_led_source_dir_marker_name(name: &str) -> Option<&'static str> {
    canonical_marker_name(JAVASCRIPT_LED_SOURCE_DIRS, name)
}

/// Whether a file name counts as package source for package-led detection:
/// detectable TypeScript source or a non-generated JavaScript file, and in
/// either case not a tooling config (a dotfile or a `*.config.*` name such as
/// `eslint.config.js` or `vite.config.ts`).
#[cfg(any(feature = "lang-typescript", test))]
pub fn is_detectable_package_source_name(name: &str) -> bool {
    let is_javascript = Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            crate::analysis::source_kind::ts_js_source_kind(extension)
                == Some(crate::analysis::source_kind::TsJsSourceKind::JavaScript)
        });
    (is_javascript && !is_detectable_generated_typescript_name(name)
        || is_detectable_typescript_source_name(name))
        && !is_javascript_tooling_config_name(name)
}

/// Tooling config files (`eslint.config.js`, `webpack.config.mjs`,
/// `.eslintrc.cjs`) say a project uses a bundler or linter, not that its own
/// code is JavaScript, so they never select the adapter on their own. Only
/// dotfiles and `*.config.*` names count; `src.js` and `rc.js` are source.
#[cfg(any(feature = "lang-typescript", test))]
fn is_javascript_tooling_config_name(name: &str) -> bool {
    name.starts_with('.') || name.contains(".config.")
}

/// Direct children only: root-level `index.js` / `test.js` style packages.
#[cfg(any(feature = "lang-typescript", test))]
fn dir_has_package_source_file(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        entry.file_type().is_ok_and(|kind| kind.is_file())
            && entry
                .file_name()
                .to_str()
                .is_some_and(is_detectable_package_source_name)
    })
}

#[cfg(any(feature = "lang-typescript", test))]
fn dir_contains_package_source(dir: &Path) -> bool {
    dir_has_package_source_file(dir)
        || child_directories(dir)
            .iter()
            .any(|child| dir_contains_package_source(child))
}

#[cfg(any(feature = "lang-typescript", test))]
fn has_typescript_project_marker(dir: &Path) -> bool {
    TYPESCRIPT_PROJECT_MARKERS
        .iter()
        .any(|marker| dir.join(marker).is_file())
}

/// The root-level markers: a project marker file, or detectable TypeScript
/// below a root source directory.
#[cfg(any(feature = "lang-typescript", test))]
///
/// `skip_hidden` keeps nested candidates from enabling the adapter through
/// source that lives only under a hidden directory; the root keeps its
/// historical walk.
fn detect_typescript_package_root(dir: &Path, skip_hidden: bool) -> bool {
    has_typescript_project_marker(dir)
        || TYPESCRIPT_SOURCE_DIR_MARKERS
            .iter()
            .any(|marker| dir_contains_typescript_source(&dir.join(marker), skip_hidden))
}

/// Workspace containers whose children are packages (npm/pnpm/yarn
/// workspaces, Nx and Turborepo layouts).
#[cfg(any(feature = "lang-typescript", test))]
pub const TYPESCRIPT_WORKSPACE_CONTAINERS: &[&str] = &["packages", "apps", "libs", "libraries"];

/// A TypeScript package one level below the root, or one level below a
/// workspace container (`packages/*`, `apps/*`, `libs/*`, `libraries/*`):
/// valibot keeps its sources in `library/`, remeda in `packages/remeda`.
/// Each candidate directory is judged by the same presence-only markers as
/// the root, and a container's package also by the package-led JavaScript
/// rule (`detect_javascript_led_root`), which is how a JavaScript-only
/// npm/yarn/pnpm workspace selects the adapter. Excluded, vendored and
/// hidden directories never count, so a `node_modules` or `dist` tree cannot
/// enable the adapter; `package.json` alone stays a non-marker (#10941).
#[cfg(any(feature = "lang-typescript", test))]
fn detect_nested_typescript_package(root: &Path) -> bool {
    child_directories(root).into_iter().any(|child| {
        let name = child
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        if has_typescript_project_marker(&child) {
            return true;
        }
        // `src`/`tests` are the root source markers themselves; the root
        // already walked them, so only their own marker counts. Every other
        // child, workspace container included, gets the root test.
        let is_source_dir = TYPESCRIPT_SOURCE_DIR_MARKERS.contains(&name);
        if !is_source_dir && detect_typescript_package_root(&child, true) {
            return true;
        }
        // A JavaScript workspace has no `tsconfig.json` and no `.ts` file:
        // its packages are package-led roots (#11336), so each container
        // child also gets that test. Only containers qualify; a `website/`
        // or tooling directory with a manifest stays a non-marker (#10941).
        TYPESCRIPT_WORKSPACE_CONTAINERS.contains(&name)
            && child_directories(&child).iter().any(|package| {
                detect_typescript_package_root(package, true) || detect_javascript_led_root(package)
            })
    })
}

/// Which nested detection input a path below the root is.
#[cfg(any(feature = "lang-typescript", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NestedDetectionInput {
    /// A package's `tsconfig.json` or `jsconfig.json`.
    ProjectMarker,
    /// Detectable TypeScript source below a package's `src`/`tests`.
    TypescriptSource,
    /// A container package's `package.json`, or its JavaScript or TypeScript
    /// source at the package root or below `src`/`test`/`tests`.
    PackageLedPresence,
}

/// The path form of [`detect_nested_typescript_package`]: whether a file at
/// these root-relative components is one of the inputs that function reads,
/// so a file watcher reloads on exactly the paths that can change its answer
/// (#15988). Names only; nothing is read, so a deleted file classifies like
/// a created one. Root-level inputs are not this function's: it answers
/// `None` for a path the root rules own.
#[cfg(any(feature = "lang-typescript", test))]
pub fn nested_typescript_detection_input<S: AsRef<str>>(
    relative: &[S],
) -> Option<NestedDetectionInput> {
    let enters =
        |name: &str| !name.starts_with('.') && !is_typescript_excluded_dir_everywhere(name);
    let (child, below) = relative.split_first()?;
    let child = child.as_ref();
    if !enters(child) {
        return None;
    }
    // `src`/`tests` are the root's own source markers: the root rules cover
    // their source, so only their project marker counts here.
    let source_dirs = typescript_source_dir_marker_name(child).is_none();
    if let Some(input) = package_detection_input(below, source_dirs, false) {
        return Some(input);
    }
    let (package, inside) = below.split_first()?;
    if !TYPESCRIPT_WORKSPACE_CONTAINERS.contains(&child) || !enters(package.as_ref()) {
        return None;
    }
    package_detection_input(inside, true, true)
}

/// The package-root tests of [`detect_nested_typescript_package`] over the
/// components below one package root.
#[cfg(any(feature = "lang-typescript", test))]
fn package_detection_input<S: AsRef<str>>(
    below: &[S],
    source_dirs: bool,
    javascript_led: bool,
) -> Option<NestedDetectionInput> {
    let enters = |name: &S| {
        !name.as_ref().starts_with('.') && !is_typescript_excluded_dir_everywhere(name.as_ref())
    };
    let (file, directories) = below.split_last()?;
    let file = file.as_ref();
    let Some((marker, deeper)) = directories.split_first() else {
        if typescript_project_marker_name(file).is_some() {
            return Some(NestedDetectionInput::ProjectMarker);
        }
        return (javascript_led
            && (javascript_led_manifest_name(file).is_some()
                || is_detectable_package_source_name(file)))
        .then_some(NestedDetectionInput::PackageLedPresence);
    };
    if !deeper.iter().all(enters) {
        return None;
    }
    if source_dirs
        && typescript_source_dir_marker_name(marker.as_ref()).is_some()
        && is_detectable_typescript_source_name(file)
    {
        return Some(NestedDetectionInput::TypescriptSource);
    }
    (javascript_led
        && javascript_led_source_dir_marker_name(marker.as_ref()).is_some()
        && is_detectable_package_source_name(file))
    .then_some(NestedDetectionInput::PackageLedPresence)
}

/// Immediate subdirectories of `dir` that a TypeScript walk would enter:
/// not excluded, not hidden, not a symlink.
#[cfg(any(feature = "lang-typescript", test))]
fn child_directories(dir: &Path) -> Vec<std::path::PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter(|entry| {
            entry.file_name().to_str().is_some_and(|name| {
                !name.starts_with('.') && !is_typescript_excluded_dir_everywhere(name)
            })
        })
        .map(|entry| entry.path())
        .collect()
}

/// Canonical root marker file name for a candidate name. Markers resolve
/// through the filesystem, so the comparison follows the host path rule.
#[cfg(any(feature = "lang-typescript", test))]
pub fn typescript_project_marker_name(name: &str) -> Option<&'static str> {
    canonical_marker_name(TYPESCRIPT_PROJECT_MARKERS, name)
}

/// Canonical root source-directory marker for a path component.
#[cfg(any(feature = "lang-typescript", test))]
pub fn typescript_source_dir_marker_name(name: &str) -> Option<&'static str> {
    canonical_marker_name(TYPESCRIPT_SOURCE_DIR_MARKERS, name)
}

#[cfg(any(feature = "lang-typescript", test))]
fn canonical_marker_name(candidates: &[&'static str], name: &str) -> Option<&'static str> {
    canonical_marker_name_on(
        candidates,
        name,
        crate::path_identity::host_paths_case_insensitive(),
    )
}

/// Explicit-rule form of [`canonical_marker_name`] so tests discriminate the
/// case-insensitive spelling on any host, mirroring the Python helper.
#[cfg(any(feature = "lang-typescript", test))]
fn canonical_marker_name_on(
    candidates: &[&'static str],
    name: &str,
    case_insensitive: bool,
) -> Option<&'static str> {
    candidates.iter().copied().find(|candidate| {
        if case_insensitive {
            candidate.eq_ignore_ascii_case(name)
        } else {
            *candidate == name
        }
    })
}

/// Whether a file name is detectable TypeScript source: a `.ts`/`.tsx`/
/// `.mts`/`.cts` extension that is not a generated-file name. Presence
/// classification only; content is never read. JavaScript alone does not
/// select the adapter.
#[cfg(any(feature = "lang-typescript", test))]
pub fn is_detectable_typescript_source_name(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            crate::analysis::source_kind::ts_js_source_kind(extension)
                == Some(crate::analysis::source_kind::TsJsSourceKind::TypeScript)
        })
        && !is_detectable_generated_typescript_name(name)
        && !is_typescript_declaration_name(name)
}

/// `.d.ts`, `.d.mts` and `.d.cts` declaration files. The adapter skips them
/// when generating findings, so declarations alone never select it.
#[cfg(any(feature = "lang-typescript", test))]
fn is_typescript_declaration_name(name: &str) -> bool {
    [".d.ts", ".d.mts", ".d.cts"]
        .iter()
        .any(|suffix| name.len() > suffix.len() && name.ends_with(suffix))
}

/// Whether a root source-directory marker contains detectable TypeScript
/// source. Presence-only; the bound value is this boolean.
#[cfg(any(feature = "lang-typescript", test))]
pub fn source_dir_contains_detectable_typescript(root: &Path, marker: &str) -> bool {
    dir_contains_typescript_source(&root.join(marker), false)
}

#[cfg(any(feature = "lang-typescript", test))]
fn dir_contains_typescript_source(dir: &Path, skip_hidden: bool) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            let hidden = skip_hidden && name.starts_with('.');
            if !hidden
                && !is_typescript_excluded_dir_everywhere(name)
                && dir_contains_typescript_source(&path, skip_hidden)
            {
                return true;
            }
        } else if file_type.is_file() && is_detectable_typescript_source_name(name) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slash_separated_handwritten_typescript_path_is_still_admitted() {
        let declared = ["a/b.ts".to_string()];
        assert!(is_declared_handwritten_typescript_path(
            &declared,
            Path::new("a/b.ts")
        ));
        assert!(declared_typescript_handwritten_under(
            &["pkg/gen/x.ts".to_string()],
            Path::new("pkg/gen")
        ));
        assert!(!is_declared_handwritten_typescript_path(
            &["A/B.ts".to_string()],
            Path::new("a/b.ts")
        ));
    }

    #[cfg(unix)]
    #[test]
    fn unix_literal_backslash_typescript_path_is_not_rewritten_to_slash() {
        let declared = ["a/b.ts".to_string()];
        assert!(
            !is_declared_handwritten_typescript_path(&declared, Path::new("a\\b.ts")),
            "Unix `\\` is a filename byte, so `a\\b.ts` must not match stored `a/b.ts`"
        );
        assert!(
            !declared_typescript_handwritten_under(
                &["pkg/gen/x.ts".to_string()],
                Path::new("pkg\\gen")
            ),
            "Unix `pkg\\gen` is not a prefix of stored `pkg/gen/x.ts`"
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_backslash_typescript_path_matches_slash_declaration() {
        assert!(is_declared_handwritten_typescript_path(
            &["a/b.ts".to_string()],
            Path::new("a\\b.ts")
        ));
        assert!(declared_typescript_handwritten_under(
            &["pkg/gen/x.ts".to_string()],
            Path::new("pkg\\gen")
        ));
    }

    #[test]
    fn non_utf8_typescript_path_is_never_admitted_as_handwritten() {
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStringExt;
            let name = std::ffi::OsString::from_wide(&[
                0x0061, 0x005C, 0xD800, 0x0062, 0x002E, 0x0074, 0x0073,
            ]);
            assert!(name.to_str().is_none(), "premise: the name is not UTF-8");
            let path = Path::new(&name);
            let lossy = path.to_string_lossy().replace('\\', "/");
            assert!(!is_declared_handwritten_typescript_path(&[lossy], path));
            assert!(!declared_typescript_handwritten_under(
                &["a/b.ts".to_string()],
                path
            ));
        }
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            let name = std::ffi::OsStr::from_bytes(b"a/\xFFb.ts");
            assert!(name.to_str().is_none(), "premise: the name is not UTF-8");
            let path = Path::new(name);
            let lossy = path.to_string_lossy().replace('\\', "/");
            assert!(
                !is_declared_handwritten_typescript_path(&[lossy], path),
                "lossy U+FFFD spelling must not admit a non-UTF-8 candidate"
            );
            assert!(!declared_typescript_handwritten_under(
                &["a/b.ts".to_string()],
                path
            ));
        }
    }

    #[test]
    fn excluded_dirs_match_components_not_substrings() {
        for path in [
            "node_modules/left-pad/index.js",
            "dist/bundle.js",
            "build/out.ts",
            "coverage/lcov-report/index.js",
            "vendor/lib.ts",
            "src/__generated__/types.ts",
            "packages/app/dist/index.js",
        ] {
            assert!(
                is_detectable_excluded_typescript_path(Path::new(path)),
                "{path} is an excluded subtree"
            );
        }
        for path in [
            "src/ok.ts",
            "src/build.ts",
            "src/vendor.ts",
            "src/coverage.ts",
            "packages/app/src/index.tsx",
            // A bare `baselines` directory is ordinary source; only the
            // compiler's `baselines/reference` and `baselines/local` children
            // are reference-output trees (#11984 item 2).
            "src/baselines/foo.ts",
            "src/reference/foo.ts",
            "src/local/foo.ts",
            "src/baselines/reference.ts",
        ] {
            assert!(
                !is_detectable_excluded_typescript_path(Path::new(path)),
                "{path} is ordinary source"
            );
        }
        for path in [
            "tests/baselines/reference/case.js",
            "tests/baselines/local/case.js",
            "src/tests/baselines/reference/nested.ts",
            "src/__snapshots__/lib.test.ts.snap",
            "packages/app/src/__snapshots__/a.ts.snap",
        ] {
            assert!(
                is_detectable_excluded_typescript_path(Path::new(path)),
                "{path} is a reference-output subtree"
            );
        }
    }

    #[test]
    fn generated_names_match_the_dotted_family_only() {
        for name in [
            "cart.generated.ts",
            "Button.generated.tsx",
            "client.generated.js",
            "view.generated.jsx",
            "types.generated.d.ts",
            "app.min.js",
            "vendor.min.mjs",
            "lib.min.cjs",
        ] {
            assert!(
                is_detectable_generated_typescript_name(name),
                "{name} is generated"
            );
        }
        for name in [
            "generated.ts",
            "regenerated.ts",
            "notgenerated.js",
            "cart.ts",
            "min.js",
            ".min.js",
            "admin.js",
            "app.min.ts",
            "app.minified.js",
        ] {
            assert!(
                !is_detectable_generated_typescript_name(name),
                "{name} is a near-miss"
            );
        }
    }

    #[test]
    fn tool_config_scripts_are_non_product_but_near_misses_are_source() {
        for path in [
            "jest.config.ts",
            "packages/core/vitest.config.mts",
            "vitest.config.e2e.ts",
            "vitest.workspace.ts",
            "apps/web/next.config.js",
            "lint-staged.config.mjs",
            ".eslintrc.cjs",
            ".mocharc.js",
            "karma.conf.js",
            "wdio.conf.ts",
        ] {
            assert!(
                is_typescript_tool_config_path(Path::new(path)),
                "{path} is a tool config"
            );
            assert!(
                is_typescript_non_product_path(Path::new(path)),
                "{path} is refused as a finding subject"
            );
        }
        for path in [
            "src/config.ts",
            "src/app.config.ts",
            "src/jest.configuration.ts",
            "jest.setup.ts",
            "src/myjest.config.ts",
            "src/jest.ts",
            "src/jest.config/loader.ts",
            "src/eslintrc.ts",
            "src/karma.conference.ts",
        ] {
            assert!(
                !is_typescript_tool_config_path(Path::new(path)),
                "{path} is ordinary source"
            );
            assert!(
                !is_typescript_non_product_path(Path::new(path)),
                "{path} stays a finding subject"
            );
        }
        assert!(is_typescript_non_product_path(Path::new(
            "packages/docs/theme/index.ts"
        )));
    }

    #[test]
    fn docs_site_directories_are_diff_excluded_but_near_misses_are_source() {
        for path in [
            "packages/docs/components/ecosystem.tsx",
            "docs/theme/index.ts",
        ] {
            assert!(
                is_typescript_docs_site_path(Path::new(path)),
                "{path} is documentation-site source"
            );
        }
        for path in [
            "src/docs.ts",
            "src/docs_helper/index.ts",
            "packages/docs-core/src/a.ts",
        ] {
            assert!(
                !is_typescript_docs_site_path(Path::new(path)),
                "{path} is a near-miss and stays ordinary source"
            );
        }
        // The walk keeps indexing `docs/`; only diff analysis excludes it.
        assert!(!is_typescript_dir_pruned_from_discovery("docs"));
        assert!(!is_detectable_excluded_typescript_path(Path::new(
            "docs/theme/index.ts"
        )));
    }

    #[test]
    fn discovery_prunes_the_same_directories_the_diff_refuses() {
        for name in TYPESCRIPT_EXCLUDED_DIRS {
            assert!(is_typescript_dir_pruned_from_discovery(name));
            assert!(is_typescript_excluded_dir_everywhere(name));
        }
        assert!(!is_typescript_dir_pruned_from_discovery("src"));
        // Path-shaped reference-output trees must not exclude a bare
        // `baselines`, `reference`, or `local` name: a real source directory
        // can use those names (#11984 item 2).
        for name in ["baselines", "reference", "local"] {
            assert!(
                !is_typescript_dir_pruned_from_discovery(name),
                "{name} is too broad to prune by name"
            );
            assert!(!is_typescript_excluded_dir_everywhere(name));
        }
    }

    fn detection_root(label: &str) -> Result<std::path::PathBuf, String> {
        let root =
            std::env::temp_dir().join(format!("ripr-ts-detect-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        Ok(root)
    }

    fn write(root: &Path, relative: &str) -> Result<(), String> {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|err| format!("mkdir: {err}"))?;
        }
        std::fs::write(&path, "export {};\n").map_err(|err| format!("write: {err}"))
    }

    #[test]
    fn detection_requires_a_marker_or_typescript_source() -> Result<(), String> {
        let root = detection_root("shape")?;
        assert!(!detect_typescript_project(&root), "empty root");
        write(&root, "package.json")?;
        assert!(
            !detect_typescript_project(&root),
            "package.json alone does not select the adapter"
        );
        write(&root, "tsconfig.json")?;
        assert!(detect_typescript_project(&root), "tsconfig.json marker");
        std::fs::remove_file(root.join("tsconfig.json")).map_err(|err| err.to_string())?;
        for extension in ["tsx", "mts", "cts"] {
            let file = format!("src/deep/app.{extension}");
            write(&root, &file)?;
            assert!(
                detect_typescript_project(&root),
                "nested {extension} source"
            );
            std::fs::remove_file(root.join(&file)).map_err(|err| err.to_string())?;
            assert!(!detect_typescript_project(&root), "removed {extension}");
        }
        std::fs::remove_dir_all(&root).map_err(|err| err.to_string())
    }

    /// A Rust crate's `tests/` holds Rust integration tests and fixtures, so
    /// JavaScript there beside a `package.json` (wasm, napi, docs tooling) is
    /// not the project's own source; `src/` and the root still count (#11418).
    #[test]
    fn rust_crate_fixture_javascript_does_not_select_the_adapter() -> Result<(), String> {
        let root = detection_root("js-fixture-in-rust")?;
        write(&root, "package.json")?;
        write(&root, "Cargo.toml")?;
        write(&root, "tests/fixtures/app/foo.js")?;
        write(&root, "test/fixtures/bar.ts")?;
        assert!(
            !detect_typescript_project(&root),
            "fixture JavaScript under tests/ beside Cargo.toml"
        );
        write(&root, "src/pricing.js")?;
        assert!(
            detect_typescript_project(&root),
            "JavaScript under src/ beside Cargo.toml still counts"
        );
        std::fs::remove_file(root.join("Cargo.toml")).map_err(|err| err.to_string())?;
        std::fs::remove_file(root.join("src/pricing.js")).map_err(|err| err.to_string())?;
        assert!(
            detect_typescript_project(&root),
            "the same tests/ JavaScript counts when there is no Cargo.toml"
        );
        Ok(())
    }

    /// #11336: a package-led root (manifest plus JavaScript/TypeScript source,
    /// Cargo or Python project or not) selects the adapter; a manifest alone,
    /// tooling config files, or excluded/generated JavaScript do not (#10941).
    #[test]
    fn javascript_led_roots_select_the_adapter() -> Result<(), String> {
        let root = detection_root("js-led")?;
        write(&root, "package.json")?;
        assert!(!detect_typescript_project(&root), "manifest only");
        write(&root, "node_modules/dep/index.js")?;
        write(&root, "dist/bundle.js")?;
        write(&root, "public/app.min.js")?;
        assert!(
            !detect_typescript_project(&root),
            "excluded and generated JavaScript"
        );
        write(&root, "eslint.config.js")?;
        write(&root, "webpack.config.mjs")?;
        write(&root, ".eslintrc.cjs")?;
        assert!(
            !detect_typescript_project(&root),
            "tooling config files are not source"
        );
        write(&root, "vite.config.ts")?;
        write(&root, "jest.config.ts")?;
        assert!(
            !detect_typescript_project(&root),
            "TypeScript tooling config is not source either"
        );
        write(&root, "index.js")?;
        assert!(detect_typescript_project(&root), "root-level JavaScript");
        write(&root, "Cargo.toml")?;
        assert!(detect_typescript_project(&root), "polyglot Rust root");
        std::fs::remove_file(root.join("Cargo.toml")).map_err(|err| err.to_string())?;
        write(&root, "pyproject.toml")?;
        assert!(detect_typescript_project(&root), "polyglot Python root");
        std::fs::remove_file(root.join("pyproject.toml")).map_err(|err| err.to_string())?;
        std::fs::remove_file(root.join("index.js")).map_err(|err| err.to_string())?;
        write(&root, "src.js")?;
        assert!(
            detect_typescript_project(&root),
            "`src.js` is source, not rc"
        );
        std::fs::remove_file(root.join("src.js")).map_err(|err| err.to_string())?;
        write(&root, "index.ts")?;
        assert!(detect_typescript_project(&root), "root-level TypeScript");
        std::fs::remove_file(root.join("index.ts")).map_err(|err| err.to_string())?;
        write(&root, "test/unit.mjs")?;
        assert!(detect_typescript_project(&root), "JavaScript under test/");
        std::fs::remove_dir_all(&root).map_err(|err| err.to_string())
    }

    /// #11419: package-led source-directory markers canonicalize with the
    /// host path rule, like the manifest and the other marker names. On a
    /// case-insensitive host (`Test`, `Src`) canonicalizes; on a
    /// case-sensitive host only the canonical spelling does.
    #[test]
    fn javascript_led_source_dir_markers_canonicalize_with_the_host_path_rule() {
        for dir in JAVASCRIPT_LED_SOURCE_DIRS {
            assert_eq!(javascript_led_source_dir_marker_name(dir), Some(*dir));
        }
        assert_eq!(javascript_led_source_dir_marker_name("lib"), None);
        let insensitive = crate::path_identity::host_paths_case_insensitive();
        for (spelling, canonical) in [("Src", "src"), ("Test", "test"), ("TESTS", "tests")] {
            assert_eq!(
                javascript_led_source_dir_marker_name(spelling),
                insensitive.then_some(canonical),
                "{spelling} canonicalizes only on a case-insensitive host"
            );
        }
        // Explicit-rule form discriminates on any host, mirroring the Python
        // marker test: the exact pre-fix comparison rejected these outright.
        for (spelling, canonical) in [("Src", "src"), ("Test", "test"), ("TESTS", "tests")] {
            assert_eq!(
                canonical_marker_name_on(JAVASCRIPT_LED_SOURCE_DIRS, spelling, true),
                Some(canonical)
            );
            assert_eq!(
                canonical_marker_name_on(JAVASCRIPT_LED_SOURCE_DIRS, spelling, false),
                None
            );
        }
        assert_eq!(
            canonical_marker_name_on(JAVASCRIPT_LED_SOURCE_DIRS, "src", false),
            Some("src")
        );
    }

    #[test]
    fn excluded_and_generated_source_does_not_enable_detection() -> Result<(), String> {
        let root = detection_root("excluded")?;
        write(&root, "src/vendor/lib.ts")?;
        write(&root, "src/node_modules/pkg/index.ts")?;
        write(&root, "src/api.generated.ts")?;
        write(&root, "src/types.d.ts")?;
        assert!(!detect_typescript_project(&root));
        write(&root, "tests/cart.test.ts")?;
        assert!(detect_typescript_project(&root), "harness sanity");
        std::fs::remove_dir_all(&root).map_err(|err| err.to_string())
    }

    #[test]
    fn declared_handwritten_files_keep_only_their_own_ancestors_reachable() {
        let declared = vec!["public/vendor/app.js".to_string()];
        assert!(declared_typescript_handwritten_under(
            &declared,
            Path::new("public")
        ));
        assert!(declared_typescript_handwritten_under(
            &declared,
            Path::new("public/vendor")
        ));
        assert!(
            declared_typescript_handwritten_under(&declared, Path::new("")),
            "the repository root is an ancestor of every declaration"
        );
        for near_miss in ["pub", "public/vend", "vendor", "public/vendor/app"] {
            assert!(
                !declared_typescript_handwritten_under(&declared, Path::new(near_miss)),
                "{near_miss} is a name prefix, not an ancestor directory"
            );
        }
        assert!(!declared_typescript_handwritten_under(&[], Path::new("")));
    }

    #[test]
    fn generated_path_form_reads_only_the_file_name() {
        assert!(is_detectable_generated_typescript_path(Path::new(
            "src/cart.generated.ts"
        )));
        assert!(is_detectable_generated_typescript_path(Path::new(
            "public/app.min.js"
        )));
        assert!(!is_detectable_generated_typescript_path(Path::new(
            "src/cart.ts"
        )));
        assert!(
            !is_detectable_generated_typescript_path(Path::new("x.generated.d/cart.ts")),
            "a generated-looking directory does not make its files generated"
        );
    }

    #[test]
    fn marker_names_canonicalize_to_their_own_table_only() {
        assert_eq!(
            javascript_led_manifest_name("package.json"),
            Some("package.json")
        );
        assert_eq!(javascript_led_manifest_name("tsconfig.json"), None);
        assert_eq!(
            typescript_project_marker_name("tsconfig.json"),
            Some("tsconfig.json")
        );
        assert_eq!(
            typescript_project_marker_name("jsconfig.json"),
            Some("jsconfig.json")
        );
        assert_eq!(typescript_project_marker_name("package.json"), None);
        assert_eq!(typescript_source_dir_marker_name("src"), Some("src"));
        assert_eq!(typescript_source_dir_marker_name("tests"), Some("tests"));
        assert_eq!(
            typescript_source_dir_marker_name("test"),
            None,
            "`test` is a package-led directory, not a TypeScript source marker"
        );
    }

    #[test]
    fn declaration_suffix_alone_is_not_a_declaration_name() {
        for declaration in ["types.d.ts", "types.d.mts", "types.d.cts"] {
            assert!(
                !is_detectable_typescript_source_name(declaration),
                "{declaration} is a declaration file"
            );
        }
        assert!(
            is_detectable_typescript_source_name(".d.ts"),
            "a bare suffix has no stem, so it is ordinary source like `min.js`"
        );
        assert!(is_detectable_typescript_source_name("card.ts"));
    }

    #[test]
    fn source_dir_marker_reports_presence_under_that_marker_only() -> Result<(), String> {
        let root = detection_root("source-dir-marker")?;
        assert!(!source_dir_contains_detectable_typescript(&root, "src"));
        write(&root, "src/deep/cart.ts")?;
        assert!(source_dir_contains_detectable_typescript(&root, "src"));
        assert!(!source_dir_contains_detectable_typescript(&root, "tests"));
        write(&root, "tests/.hidden/cart.test.ts")?;
        assert!(
            source_dir_contains_detectable_typescript(&root, "tests"),
            "the root source walk keeps its historical hidden-directory walk"
        );
        std::fs::remove_dir_all(&root).map_err(|err| err.to_string())
    }

    /// One level below the root, or one level below a workspace container,
    /// a package is judged by the root markers; a non-container directory's
    /// grandchildren, hidden and excluded children never count.
    #[test]
    fn nested_packages_select_the_adapter_only_at_the_documented_depths() -> Result<(), String> {
        let root = detection_root("nested")?;
        write(&root, "library/src/deep/index.ts")?;
        assert!(
            detect_typescript_project(&root),
            "valibot-style `library/src` below a non-source child"
        );
        std::fs::remove_dir_all(root.join("library")).map_err(|err| err.to_string())?;

        write(&root, "docs/site/src/index.ts")?;
        assert!(
            !detect_typescript_project(&root),
            "a non-container child's grandchild is not a package"
        );
        write(&root, "packages/remeda/src/deep/index.ts")?;
        assert!(
            detect_typescript_project(&root),
            "a workspace container's child is a package"
        );
        std::fs::remove_dir_all(root.join("packages")).map_err(|err| err.to_string())?;

        write(&root, "lib/.cache/src/index.ts")?;
        write(&root, "lib/src/.hidden/index.ts")?;
        assert!(
            !detect_typescript_project(&root),
            "nested candidates skip hidden directories"
        );
        write(&root, "node_modules/tsconfig.json")?;
        write(&root, "dist/tsconfig.json")?;
        write(&root, ".config/tsconfig.json")?;
        assert!(
            !detect_typescript_project(&root),
            "excluded and hidden children never carry a marker"
        );
        write(&root, "app/tsconfig.json")?;
        assert!(detect_typescript_project(&root), "child marker sanity");
        std::fs::remove_dir_all(&root).map_err(|err| err.to_string())
    }

    /// A JavaScript-only workspace: the root manifest holds no source, each
    /// package is a package-led root. Only a workspace container's package
    /// counts, and only with source beside its manifest.
    /// #15988: the path form names the inputs the nested detector reads.
    #[test]
    fn nested_detection_inputs_classify_like_the_detector() {
        let kind = |relative: &str| {
            nested_typescript_detection_input(&relative.split('/').collect::<Vec<_>>())
        };
        for marker in [
            "library/tsconfig.json",
            "packages/tsconfig.json",
            "packages/app/tsconfig.json",
            "apps/web/jsconfig.json",
            "src/tsconfig.json",
        ] {
            assert_eq!(
                kind(marker),
                Some(NestedDetectionInput::ProjectMarker),
                "{marker}"
            );
        }
        for source in [
            "library/src/index.ts",
            "library/tests/deep/a.mts",
            "packages/src/index.ts",
            "packages/app/src/index.ts",
            "libs/core/tests/a.tsx",
            "libraries/ui/src/deep/view.cts",
        ] {
            assert_eq!(
                kind(source),
                Some(NestedDetectionInput::TypescriptSource),
                "{source}"
            );
        }
        for input in [
            "packages/app/package.json",
            "apps/web/package.json",
            "packages/app/index.js",
            "packages/app/src/index.js",
            "packages/app/src/deep/view.jsx",
            "libs/core/test/a.mjs",
            "libraries/ui/tests/a.cjs",
        ] {
            assert_eq!(
                kind(input),
                Some(NestedDetectionInput::PackageLedPresence),
                "{input}"
            );
        }
        for non_input in [
            // Root-level inputs belong to the root rules.
            "tsconfig.json",
            "package.json",
            "src/index.ts",
            "tests/deep/a.ts",
            // Only a workspace container's packages are package-led roots.
            "tools/gen/package.json",
            "website/package.json",
            "website/index.js",
            "website/src/app.js",
            "packages/package.json",
            // One package level only.
            "packages/app/nested/package.json",
            "packages/app/nested/src/index.ts",
            "packages/scope/app/tsconfig.json",
            "library/deep/src/index.ts",
            // Hidden and excluded directories are never entered.
            ".github/src/index.ts",
            "node_modules/pkg/tsconfig.json",
            "packages/node_modules/package.json",
            "packages/.cache/package.json",
            "packages/app/src/node_modules/p/i.js",
            "packages/app/src/.hidden/i.ts",
            "library/src/.hidden/i.ts",
            // Names the root rules refuse stay refused in a package.
            "packages/app/eslint.config.js",
            "packages/app/src/types.d.ts",
            "packages/app/lib/app.js",
            "library/src/api.generated.ts",
        ] {
            assert_eq!(kind(non_input), None, "{non_input}");
        }
    }

    /// The path form and the detector agree on a real tree: each input it
    /// names, created alone, is enough for the detector to select the adapter.
    #[test]
    fn each_nested_detection_input_alone_selects_the_adapter() -> Result<(), String> {
        for (index, files) in [
            &["library/tsconfig.json"][..],
            &["library/src/index.ts"],
            &["packages/app/src/index.ts"],
            &["packages/app/package.json", "packages/app/index.js"],
            &[
                "packages/app/package.json",
                "packages/app/src/deep/view.jsx",
            ],
        ]
        .into_iter()
        .enumerate()
        {
            let root = std::env::temp_dir()
                .join(format!("ripr-nested-input-{}-{index}", std::process::id()));
            for file in files {
                assert!(
                    nested_typescript_detection_input(&file.split('/').collect::<Vec<_>>())
                        .is_some(),
                    "{file}"
                );
                let path = root.join(file);
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                std::fs::write(&path, "{}").map_err(|e| e.to_string())?;
            }
            let detected = detect_nested_typescript_package(&root);
            let _cleanup = std::fs::remove_dir_all(&root);
            assert!(detected, "{files:?}");
        }
        Ok(())
    }

    #[test]
    fn javascript_workspace_packages_select_the_adapter() -> Result<(), String> {
        let root = detection_root("js-workspace")?;
        write(&root, "package.json")?;
        write(&root, "packages/app/package.json")?;
        assert!(
            !detect_typescript_project(&root),
            "a package manifest with no source"
        );
        write(&root, "packages/tool/src/index.js")?;
        assert!(
            !detect_typescript_project(&root),
            "JavaScript source with no package manifest"
        );
        write(&root, "packages/app/node_modules/dep/index.js")?;
        write(&root, "packages/app/dist/index.js")?;
        write(&root, "packages/app/eslint.config.js")?;
        assert!(
            !detect_typescript_project(&root),
            "dependencies, build output and tooling config are not source"
        );
        write(&root, "website/package.json")?;
        write(&root, "website/src/index.js")?;
        write(&root, "tools/gen/package.json")?;
        write(&root, "tools/gen/src/index.js")?;
        assert!(
            !detect_typescript_project(&root),
            "a package outside the workspace containers stays a non-marker"
        );
        write(&root, "packages/app/src/index.js")?;
        assert!(
            detect_typescript_project(&root),
            "a container package with a manifest and JavaScript source"
        );
        std::fs::remove_dir_all(root.join("packages")).map_err(|err| err.to_string())?;
        write(&root, "apps/web/package.json")?;
        write(&root, "apps/web/index.mjs")?;
        assert!(
            detect_typescript_project(&root),
            "every container name, source at the package root"
        );
        std::fs::remove_dir_all(&root).map_err(|err| err.to_string())
    }
}
