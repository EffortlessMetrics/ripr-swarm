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

/// Directory name, directly under the repository root, whose files are build,
/// release and maintenance scripts (#17404): react-hook-form's
/// `scripts/rollup/createRollupConfig.js` and `scripts/apiExtractor.js`.
const TYPESCRIPT_ROOT_SCRIPTS_DIR: &str = "scripts";

/// Whether a changed TypeScript/JavaScript file sits under the
/// repository-root `scripts/` directory (#17404).
///
/// A build tool or a package.json script runs these files; no test imports
/// them, so "add a test that calls it" is wrong advice. Only the root
/// directory counts, like the root-only Python `setup.py` rule: a `scripts`
/// directory deeper in the tree (`src/scripts/`, `packages/app/scripts/`) can
/// hold shipped code, and a path alone cannot tell the two apart, so it stays
/// ordinary source. Like the other non-product rules this is diff-only and a
/// script with real, tested logic opts back in with `[languages.typescript]
/// handwritten_files`. Near-misses stay source: `scripts.ts`,
/// `my-scripts/build.ts`, `src/scripts/run.ts`.
pub fn is_typescript_root_scripts_path(path: &Path) -> bool {
    let mut normal = path
        .components()
        .filter(|component| !matches!(component, std::path::Component::CurDir));
    let first_is_scripts = matches!(
        normal.next(),
        Some(std::path::Component::Normal(name)) if name == TYPESCRIPT_ROOT_SCRIPTS_DIR
    );
    first_is_scripts && normal.next().is_some()
}

/// Whether a TypeScript/JavaScript file is refused as a finding subject while
/// staying in the workspace walk: a docs-site file, a tool configuration
/// script or a file under the root `scripts/` directory. The diff loop, the
/// pipeline's admitted-diff measure and repo-mode selection share this one
/// answer; each applies the `handwritten_files` opt-in itself.
pub fn is_typescript_non_product_path(path: &Path) -> bool {
    is_typescript_docs_site_path(path)
        || is_typescript_tool_config_path(path)
        || is_typescript_root_scripts_path(path)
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
/// `src`/`lib`/`test`/`tests`/`__tests__`/`resources` (beside a `Cargo.toml`, only the root and `src`: Rust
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
/// package-led root. Beside a `Cargo.toml`, only `src` counts. `lib` and
/// `__tests__` cover the common Jest layout (#17738), and `resources` a
/// Laravel app, whose front end is in `resources/js` (#21316); `package.json` plus
/// source there is still required. Named vendored/build directories
/// (`node_modules`, `vendor`, `dist`, ...) and hidden directories stay
/// excluded, but a committed bundle or compiled output directly in `lib/`
/// still counts as source, as it already does under `src/`.
#[cfg(any(feature = "lang-typescript", test))]
pub const JAVASCRIPT_LED_SOURCE_DIRS: &[&str] =
    &["src", "lib", "test", "tests", "__tests__", "resources"];

/// Canonical root manifest name for a candidate name (host path rule).
#[cfg(any(feature = "lang-typescript", test))]
pub fn javascript_led_manifest_name(name: &str) -> Option<&'static str> {
    canonical_marker_name(JAVASCRIPT_LED_MANIFESTS, name)
}

/// Canonical root source-directory marker (`src`, `lib`, `test`,
/// `tests`, `__tests__` or `resources`) for a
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
/// Anywhere else a package counts only by its own project marker
/// ([`marker_below_product_directories`]).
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
    }) || marker_below_product_directories(root, 0)
}

/// How many directories below the root a project marker still selects
/// TypeScript (`bindings/node/tsconfig.json`, `web/packages/x/tsconfig.json`),
/// as deep as a nested Python package turns Python on.
#[cfg(any(feature = "lang-typescript", test))]
const NESTED_PROJECT_MARKER_MAX_DEPTH: usize = 3;

/// Directories that hold sample, test or documentation projects, which say
/// nothing about the repository's own languages. Read only for a marker more
/// than one level below the root (#23646).
#[cfg(any(feature = "lang-typescript", test))]
const SUPPORT_DIRS: &[&str] = &[
    "__fixtures__",
    "__tests__",
    "bench",
    "benches",
    "benchmark",
    "benchmarks",
    "doc",
    "docs",
    "e2e",
    "example",
    "examples",
    "fixture",
    "fixtures",
    "sample",
    "samples",
    "template",
    "templates",
    "test",
    "testdata",
    "tests",
    "third-party",
    "third_party",
    "website",
];

#[cfg(any(feature = "lang-typescript", test))]
fn is_support_dir(name: &str) -> bool {
    SUPPORT_DIRS
        .iter()
        .any(|directory| directory.eq_ignore_ascii_case(name))
}

/// Whether a project marker sits at most [`NESTED_PROJECT_MARKER_MAX_DEPTH`]
/// directories below the root, and none of them is a support directory.
/// `depth` counts the directories above `dir`.
#[cfg(any(feature = "lang-typescript", test))]
fn marker_below_product_directories(dir: &Path, depth: usize) -> bool {
    depth < NESTED_PROJECT_MARKER_MAX_DEPTH
        && child_directories(dir)
            .iter()
            .filter(|child| {
                child
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| !is_support_dir(name))
            })
            .any(|child| {
                has_typescript_project_marker(child)
                    || marker_below_product_directories(child, depth + 1)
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
    /// source at the package root or below `src`/`lib`/`test`/`tests`/`__tests__`/`resources`.
    PackageLedPresence,
}

/// The path form of the nested-package rule in [`detect_typescript_project`]:
/// whether a file at these root-relative components is one of the inputs that
/// rule reads,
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
    if let Some((file, directories)) = relative.split_last()
        && (1..=NESTED_PROJECT_MARKER_MAX_DEPTH).contains(&directories.len())
        && typescript_project_marker_name(file.as_ref()).is_some()
        && directories
            .iter()
            .all(|name| enters(name.as_ref()) && !is_support_dir(name.as_ref()))
    {
        return Some(NestedDetectionInput::ProjectMarker);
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
mod tests;
