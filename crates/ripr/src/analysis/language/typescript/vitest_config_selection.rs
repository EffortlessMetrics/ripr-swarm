//! #17986: a Vitest test file the project's Vitest config leaves out does
//! not run, so its assertions cannot notice a change.
//!
//! `discovery::is_test_file` recognizes test files by convention. Vitest
//! runs the files its `test.include` patterns match (by default
//! `**/*.{test,spec}.?(c|m)[jt]s?(x)`) minus those its `test.exclude`
//! patterns match, relative to the config's directory. A file outside that
//! selection is indexed for reach but its tests earn no credit.
//!
//! Bounded and withdraw-on-proof only. A file that imports `vitest` is
//! weighed (the caller checks the parsed imports). A file that loads no
//! runner module at all is weighed only as a Vitest globals file: the
//! config's `test.globals` is the literal `true`, and no `package.json`
//! between the file and the analysis root names another test runner in
//! its scripts, its dependency tables or a top-level config key, starts one
//! under a wrapper's name (`react-scripts test`, `ng test`) or names a test
//! path in a script, and no directory there holds a runner's own
//! configuration file (another runner may run a file Vitest leaves out). The
//! file keeps its reading unless all of this holds:
//!
//! - the nearest directory at or above the file that holds a
//!   `vitest.config.*` or `vite.config.*` holds exactly one config Vitest
//!   would read there (one `vitest.config.*`, or, without one, one
//!   `vite.config.*`), and no directory above it holds another;
//! - no other workspace file is named like a second Vitest setup
//!   (`vitest.workspace.*`, `vitest.e2e.config.ts`, ...);
//! - the config's default export is an object literal, or one
//!   `defineConfig(..)` call around an object literal, whose `test` value
//!   is an object literal. A spread, a computed or repeated key, `extends`,
//!   a root-level `root`, a `mergeConfig` anywhere, or `root`, `dir`,
//!   `projects`, `workspace`, `includeSource` or `typecheck` inside `test`
//!   refuses the config;
//! - `include` and `exclude`, when present, are arrays of plain string
//!   literals. A pattern is read only in the dialect `path_glob_matches`
//!   reads exactly as Vitest does: literal characters, `*`, `?`, and `**`
//!   as a whole segment, relative, without `!`. An `include` pattern may
//!   also use the brace and extglob groups `expand_pattern` expands, whose
//!   union only widens what is included;
//! - the `package.json` in the config's own directory runs `vitest` in a
//!   plain form (`vitest`, `vitest run`, `vitest watch` and a few flags that
//!   select no files), and no other `package.json` between the file and the
//!   analysis root runs `vitest` at all. Vitest's root is the directory it
//!   is started in, and it looks for its config from there upward, so a
//!   script elsewhere may never read this config, or may read it with the
//!   patterns relative to another directory. A file filter, `--config`,
//!   `--root`, `--dir` or `--project` may run what the config leaves out;
//! - no path segment of the file starts with `.` (runners differ there);
//! - no other workspace file names the file in a relative module specifier
//!   (a selected file that loads it runs its tests).
//!
//! Then the file is withdrawn when an `exclude` pattern matches it, or when
//! no `include` pattern (the configured ones, else Vitest's default) does.

use super::admission::models_runner_source;
use super::bounded_read::{config_regular_file_present, read_config_capped};
use super::parse::parse_on_worker;
use super::paths::normalized_path;
use super::setup_file_mocks::parent_dir;
use super::source_type_for;
use crate::analysis::path_glob::path_glob_matches;
use oxc_ast::ast::{
    Argument, ArrayExpressionElement, ExportDefaultDeclarationKind, Expression, ObjectExpression,
    ObjectPropertyKind, PropertyKind, Statement,
};
use oxc_ast::ast::{ImportDeclarationSpecifier, ImportOrExportKind};
use oxc_parser::Parser;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The condition text a test of an unselected file is indexed under.
pub(crate) const NOT_SELECTED: &str = "the Vitest config does not select this file";

const CONFIG_EXTENSIONS: [&str; 6] = ["ts", "mts", "cts", "js", "mjs", "cjs"];
/// Keys of the `test` object that move the root, add other projects, or add
/// files to the run by another route.
const REFUSED_TEST_KEYS: [&str; 6] = [
    "root",
    "dir",
    "projects",
    "workspace",
    "includeSource",
    "typecheck",
];
/// Root-level keys that move the base or compose another config.
const REFUSED_ROOT_KEYS: [&str; 2] = ["root", "extends"];
/// Words after `vitest` in a script that select no files.
const PLAIN_SCRIPT_WORDS: [&str; 9] = [
    "run",
    "watch",
    "dev",
    "--run",
    "--watch",
    "--coverage",
    "--silent",
    "--ui",
    "--passWithNoTests",
];

/// What a readable config selects. The default is Vitest's own.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Selection {
    /// `test.include`, expanded to plain globs; `None` for Vitest's default.
    include: Option<Vec<String>>,
    /// `test.exclude`; empty when the config has none.
    exclude: Vec<String>,
    /// `test.globals` is the literal `true`.
    pub(super) globals: bool,
    /// Workspace-relative paths named in `test.setupFiles` / `setupFilesAfterEnv`.
    setup_files: Vec<String>,
}

/// Per-analysis reader: one config parse and one manifest read per directory.
#[derive(Default)]
pub(crate) struct VitestConfigSelection {
    /// Config directory (workspace-relative) and what its config selects;
    /// `None` when the workspace's Vitest setup cannot be bounded.
    configs: Option<Vec<(String, Option<Selection>)>>,
    scripts: HashMap<PathBuf, Scripts>,
    /// Whether a directory's `package.json` or files name another test runner.
    other_runners: HashMap<PathBuf, bool>,
}

impl VitestConfigSelection {
    /// The withdrawal condition for the tests of `relative`
    /// (workspace-relative test file), when the one Vitest config above it
    /// provably leaves the file out. `imports_vitest` is false for a file
    /// that loads no runner module: it is weighed only where Vitest
    /// provides the globals and no other runner is named.
    pub(crate) fn unselected(
        &mut self,
        root: &Path,
        relative: &Path,
        sources: &HashMap<PathBuf, String>,
        imports_vitest: bool,
        loads: &super::workspace_test_loads::WorkspaceTestLoads,
    ) -> Option<&'static str> {
        let normalized = normalized_path(relative);
        if normalized
            .split('/')
            .any(|segment| segment.starts_with('.'))
        {
            return None;
        }
        let configs = self
            .configs
            .get_or_insert_with(|| config_directories(sources).unwrap_or_default());
        // The nearest config directory at or above the file; none above it.
        let mut above = configs
            .iter()
            .filter(|(directory, _)| directory_holds(directory, &normalized));
        let (directory, selection) = above.next()?;
        if above.next().is_some() {
            return None;
        }
        let selection = selection.as_ref()?;
        if !imports_vitest && !selection.globals {
            return None;
        }
        let in_root = if directory.is_empty() {
            normalized.as_str()
        } else {
            normalized.get(directory.len() + 1..)?
        };
        if selects(selection, in_root)
            || selection.setup_files.iter().any(|path| path == &normalized)
        {
            return None;
        }
        // Vitest's root is the directory it is started in: only a plain
        // script in the config's own directory is known to read this config
        // with these patterns.
        let config_directory = directory.clone();
        let mut manifest_directory = parent_dir(&normalized).to_string();
        let mut started_beside_config = false;
        loop {
            let scripts = *self
                .scripts
                .entry(root.join(&manifest_directory))
                .or_insert_with_key(|directory| read_scripts(root, directory));
            match scripts {
                Scripts::NoVitest => {}
                Scripts::Plain if manifest_directory == config_directory => {
                    started_beside_config = true;
                }
                Scripts::Plain | Scripts::Other => return None,
            }
            // A globals file names no runner of its own, so another runner
            // named here may be the one that runs it.
            if !imports_vitest
                && *self
                    .other_runners
                    .entry(root.join(&manifest_directory))
                    .or_insert_with_key(|directory| names_other_runner(root, directory, "vitest"))
            {
                return None;
            }
            if manifest_directory.is_empty() {
                break;
            }
            manifest_directory = parent_dir(&manifest_directory).to_string();
        }
        if !started_beside_config {
            return None;
        }
        (!loads.loads(&normalized)).then_some(NOT_SELECTED)
    }
}

/// The limitation text for a test withdrawn by this pass.
pub(crate) fn why_not_actionable(file: &Path, condition: &str) -> Option<String> {
    condition.contains(NOT_SELECTED).then(|| {
        format!(
            "the recognized test file `{}` is outside what the project's Vitest config runs, so its tests do not run; they are indexed for reach but their assertions earn no credit",
            normalized_path(file),
        )
    })
}

fn directory_holds(directory: &str, file: &str) -> bool {
    directory.is_empty()
        || file
            .strip_prefix(directory)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// Whether the config runs the file at `in_root` (relative to its directory).
pub(super) fn selects(selection: &Selection, in_root: &str) -> bool {
    if selection
        .exclude
        .iter()
        .any(|pattern| path_glob_matches(pattern, in_root))
    {
        return false;
    }
    match &selection.include {
        Some(include) => include
            .iter()
            .any(|pattern| path_glob_matches(pattern, in_root)),
        None => default_include_matches(in_root),
    }
}

/// Vitest's default include, `**/*.{test,spec}.?(c|m)[jt]s?(x)`.
fn default_include_matches(in_root: &str) -> bool {
    let name = in_root.rsplit('/').next().unwrap_or(in_root);
    let Some((stem, extension)) = name.rsplit_once('.') else {
        return false;
    };
    let extension = extension.strip_suffix('x').unwrap_or(extension);
    let extension = extension
        .strip_prefix(['c', 'm'])
        .filter(|rest| rest.len() == 2)
        .unwrap_or(extension);
    matches!(extension, "js" | "ts")
        && stem
            .rsplit_once('.')
            .is_some_and(|(base, kind)| !base.is_empty() && matches!(kind, "test" | "spec"))
}

/// Every directory that holds a Vitest config, with what that config
/// selects. `None` when a workspace file is named like a second Vitest
/// setup, so no config can be trusted to bound the run.
fn config_directories(
    sources: &HashMap<PathBuf, String>,
) -> Option<Vec<(String, Option<Selection>)>> {
    // directory -> (vitest configs, vite configs)
    let mut found: HashMap<String, (Vec<&PathBuf>, Vec<&PathBuf>)> = HashMap::new();
    for file in sources.keys() {
        let normalized = normalized_path(file);
        let name = normalized.rsplit('/').next().unwrap_or(&normalized);
        let directory = parent_dir(&normalized).to_string();
        match config_kind(name) {
            Some(ConfigKind::Vitest) => found.entry(directory).or_default().0.push(file),
            Some(ConfigKind::Vite) => found.entry(directory).or_default().1.push(file),
            Some(ConfigKind::Other) => return None,
            None => {}
        }
    }
    let mut directories: Vec<(String, Option<Selection>)> = found
        .into_iter()
        .map(|(directory, (vitest, vite))| {
            let config = match (vitest.as_slice(), vite.as_slice()) {
                ([one], _) | ([], [one]) => Some(*one),
                _ => None,
            };
            let selection = config.and_then(|file| {
                sources
                    .get(file)
                    .and_then(|source| config_selection(file, source))
            });
            (directory, selection)
        })
        .collect();
    directories.sort_by(|left, right| left.0.cmp(&right.0));
    Some(directories)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ConfigKind {
    Vitest,
    Vite,
    /// A file named for Vitest that is not the one config it reads by
    /// default: a workspace file, or a config some command names.
    Other,
}

fn config_kind(name: &str) -> Option<ConfigKind> {
    let (stem, extension) = name.rsplit_once('.')?;
    let module = CONFIG_EXTENSIONS.contains(&extension);
    match stem {
        "vitest.config" if module => Some(ConfigKind::Vitest),
        "vite.config" if module => Some(ConfigKind::Vite),
        _ if (stem.starts_with("vitest.") || stem.starts_with("vite."))
            && (module || extension == "json") =>
        {
            Some(ConfigKind::Other)
        }
        _ => None,
    }
}

/// What a config source selects; `None` when it cannot be read exactly.
pub(super) fn config_selection(file: &Path, source: &str) -> Option<Selection> {
    if source.contains("mergeConfig") {
        return None;
    }
    let file = file.to_path_buf();
    parse_on_worker(&file, source, |file, source, allocator| {
        let ret = Parser::new(allocator, source, source_type_for(file)).parse();
        if !ret.errors.is_empty() {
            return None;
        }
        let program = &ret.program;
        let normalized_config = normalized_path(file);
        let config_directory = parent_dir(&normalized_config);
        let mut exported: Option<&Expression<'_>> = None;
        for statement in &program.body {
            match statement {
                Statement::ImportDeclaration(_) => {}
                Statement::ExportDefaultDeclaration(declaration) if exported.is_none() => {
                    if matches!(
                        declaration.declaration,
                        ExportDefaultDeclarationKind::FunctionDeclaration(_)
                            | ExportDefaultDeclarationKind::ClassDeclaration(_)
                    ) {
                        return None;
                    }
                    exported = Some(declaration.declaration.as_expression()?);
                }
                // Any other statement may change what the export means.
                _ => return None,
            }
        }
        let object = match exported?.get_inner_expression() {
            Expression::ObjectExpression(object) => object,
            Expression::CallExpression(call) => {
                let Expression::Identifier(callee) = &call.callee else {
                    return None;
                };
                let [Argument::ObjectExpression(object)] = call.arguments.as_slice() else {
                    return None;
                };
                if call.optional || !known_define_config_wrapper(program, callee.name.as_str()) {
                    return None;
                }
                object
            }
            _ => return None,
        };
        if has_inline_config_plugin(object) {
            return None;
        }
        let test = plain_property(object, "test", &REFUSED_ROOT_KEYS)?;
        let Some(Expression::ObjectExpression(test)) = test.map(Expression::get_inner_expression)
        else {
            // No `test` key: Vitest's defaults, nothing this pass withdraws
            // on beyond the default include.
            return test.is_none().then(|| Selection {
                include: None,
                exclude: Vec::new(),
                globals: false,
                setup_files: Vec::new(),
            });
        };
        let include = match plain_property(test, "include", &REFUSED_TEST_KEYS)? {
            Some(value) => Some(include_patterns(value)?),
            None => None,
        };
        let exclude = match plain_property(test, "exclude", &REFUSED_TEST_KEYS)? {
            Some(value) => exclude_patterns(value)?,
            None => Vec::new(),
        };
        // The `include` lookup above already refused a spread and every
        // refused key, so only `globals` itself can be unreadable here. That
        // leaves the file patterns as read: they still bound a file that
        // imports `vitest`.
        let globals = plain_property(test, "globals", &REFUSED_TEST_KEYS)
            .flatten()
            .is_some_and(|value| {
                matches!(
                    value.get_inner_expression(),
                    Expression::BooleanLiteral(literal) if literal.value
                )
            });
        Some(Selection {
            include,
            exclude,
            globals,
            setup_files: setup_file_paths(config_directory, test),
        })
    })
    .ok()
    .flatten()
}

fn known_define_config_wrapper(program: &oxc_ast::ast::Program<'_>, name: &str) -> bool {
    program.body.iter().any(|statement| {
        let Statement::ImportDeclaration(import) = statement else {
            return false;
        };
        matches!(import.source.value.as_str(), "vitest/config" | "vite")
            && import.import_kind != ImportOrExportKind::Type
            && import
                .specifiers
                .iter()
                .flatten()
                .any(|specifier| match specifier {
                    ImportDeclarationSpecifier::ImportSpecifier(binding) => {
                        binding.local.name == name
                            && binding.imported.name() == "defineConfig"
                            && binding.import_kind != ImportOrExportKind::Type
                    }
                    ImportDeclarationSpecifier::ImportDefaultSpecifier(binding) => {
                        binding.local.name == name && name == "defineConfig"
                    }
                    _ => false,
                })
    })
}

fn has_inline_config_plugin(object: &ObjectExpression<'_>) -> bool {
    let Some(Some(value)) = plain_property(object, "plugins", &REFUSED_ROOT_KEYS) else {
        return false;
    };
    let Expression::ArrayExpression(plugins) = value.get_inner_expression() else {
        return false;
    };
    plugins.elements.iter().any(|element| {
        let ArrayExpressionElement::ObjectExpression(plugin) = element else {
            return false;
        };
        plugin.properties.iter().any(|property| {
            let ObjectPropertyKind::ObjectProperty(property) = property else {
                return false;
            };
            property.key.static_name().as_deref() == Some("config")
                && (property.method
                    || matches!(
                        property.value.get_inner_expression(),
                        Expression::FunctionExpression(_) | Expression::ArrowFunctionExpression(_)
                    ))
        })
    })
}

fn setup_file_paths(config_directory: &str, test: &ObjectExpression<'_>) -> Vec<String> {
    let mut paths = Vec::new();
    for key in ["setupFiles", "setupFilesAfterEnv"] {
        let Some(Some(value)) = plain_property(test, key, &REFUSED_TEST_KEYS) else {
            continue;
        };
        let Some(entries) = literal_strings(value) else {
            continue;
        };
        for entry in entries {
            paths.extend(resolve_setup_entry(config_directory, &entry));
        }
    }
    paths
}

fn resolve_setup_entry(config_directory: &str, entry: &str) -> Vec<String> {
    let text = entry.trim();
    if text.is_empty() || text.starts_with('<') {
        return Vec::new();
    }
    let joined = if text.starts_with("./") || text.starts_with("../") {
        super::setup_file_mocks::join_normalized(config_directory, text)
    } else if text.starts_with('/') {
        None
    } else {
        super::setup_file_mocks::join_normalized(config_directory, text)
            .or_else(|| Some(text.to_string()))
    };
    let Some(mut base) = joined else {
        return Vec::new();
    };
    base = base.trim_end_matches('/').to_string();
    super::setup_file_mocks::module_file_candidates(&base)
}

/// The value of `key` in `object`: `Some(None)` when absent. `None` when the
/// object has a spread, a computed key, an accessor or method, a refused
/// key, or `key` twice.
fn plain_property<'b, 'a>(
    object: &'b ObjectExpression<'a>,
    key: &str,
    refused: &[&str],
) -> Option<Option<&'b Expression<'a>>> {
    let mut value = None;
    for property in &object.properties {
        let ObjectPropertyKind::ObjectProperty(property) = property else {
            return None;
        };
        if property.computed {
            return None;
        }
        let name = property.key.static_name()?;
        if refused.contains(&name.as_ref()) {
            return None;
        }
        if name != key {
            continue;
        }
        if property.kind != PropertyKind::Init
            || property.shorthand
            || property.method
            || value.is_some()
        {
            return None;
        }
        value = Some(&property.value);
    }
    Some(value)
}

fn literal_strings(value: &Expression<'_>) -> Option<Vec<String>> {
    let Expression::ArrayExpression(array) = value.get_inner_expression() else {
        return None;
    };
    array
        .elements
        .iter()
        .map(|element| match element {
            ArrayExpressionElement::StringLiteral(literal) => Some(literal.value.to_string()),
            _ => None,
        })
        .collect()
}

/// `exclude` entries, each one read exactly or not at all.
fn exclude_patterns(value: &Expression<'_>) -> Option<Vec<String>> {
    let patterns = literal_strings(value)?;
    patterns
        .iter()
        .all(|pattern| is_plain_glob(pattern))
        .then_some(patterns)
}

/// `include` entries expanded to plain globs. The expansion may only widen
/// the match, which keeps "matches no include pattern" true.
fn include_patterns(value: &Expression<'_>) -> Option<Vec<String>> {
    let mut expanded = Vec::new();
    for pattern in literal_strings(value)? {
        if pattern.starts_with('!') {
            return None;
        }
        expanded.extend(super::runner_test_include::expand_pattern(&pattern)?);
    }
    expanded
        .iter()
        .all(|pattern| is_plain_glob(pattern))
        .then_some(expanded)
}

/// A relative glob `path_glob_matches` reads the way Vitest's matcher does.
fn is_plain_glob(pattern: &str) -> bool {
    !pattern.is_empty()
        && !pattern.starts_with('/')
        && !pattern.ends_with('/')
        && pattern.split('/').all(|segment| {
            !segment.is_empty()
                && segment != "."
                && segment != ".."
                && (segment == "**" || !segment.contains("**"))
                && segment.chars().all(|character| {
                    character.is_ascii_alphanumeric()
                        || matches!(character, '_' | '-' | '.' | '*' | '?')
                })
        })
}

/// How the scripts of one `package.json` run Vitest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Scripts {
    /// No manifest here, or none of its scripts names `vitest`.
    NoVitest,
    /// Every script that names `vitest` runs it in a form that selects no
    /// files of its own.
    Plain,
    /// A script this pass does not read, or an unreadable manifest.
    Other,
}

fn read_scripts(workspace_root: &Path, directory: &Path) -> Scripts {
    let manifest = directory.join("package.json");
    let Ok(text) = read_config_capped(workspace_root, &manifest) else {
        return if config_regular_file_present(workspace_root, &manifest) {
            Scripts::Other
        } else {
            Scripts::NoVitest
        };
    };
    manifest_scripts(&text)
}

pub(super) fn manifest_scripts(text: &str) -> Scripts {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return Scripts::Other;
    };
    let Some(scripts) = value.get("scripts") else {
        return Scripts::NoVitest;
    };
    let Some(scripts) = scripts.as_object() else {
        return Scripts::Other;
    };
    let mut runs_vitest = false;
    for command in scripts.values() {
        let Some(command) = command.as_str() else {
            return Scripts::Other;
        };
        if !command.contains("vitest") {
            continue;
        }
        runs_vitest = true;
        let plain = command.split("&&").all(|part| {
            let mut words = part.split_whitespace();
            match words.next() {
                Some("vitest") => words.all(|word| PLAIN_SCRIPT_WORDS.contains(&word)),
                // A directory change moves Vitest's root.
                Some("cd" | "pushd") => false,
                _ => !part.contains("vitest"),
            }
        });
        if !plain {
            return Scripts::Other;
        }
    }
    if runs_vitest {
        Scripts::Plain
    } else {
        Scripts::NoVitest
    }
}

/// Words that name another test runner in a script, a dependency name or a
/// top-level manifest key. Matched as substrings, so the list only ever
/// refuses more than it needs to.
const OTHER_RUNNER_WORDS: [&str; 19] = [
    "jest",
    "mocha",
    "ava",
    "jasmine",
    "tap",
    "uvu",
    "ubq",
    "japa",
    "qunit",
    "karma",
    "playwright",
    "cypress",
    "wdio",
    "webdriver",
    "test-runner",
    "--test",
    "bun",
    "deno",
    "lab",
];
/// Script words that start Jest, Karma or a workspace's own test target under
/// another name. Matched like [`OTHER_RUNNER_WORDS`], in scripts only.
const RUNNER_WRAPPER_WORDS: [&str; 6] = [
    "react-scripts",
    "react-app-rewired",
    "craco",
    "vue-cli-service",
    "ng test",
    "nx test",
];
/// How a runner's own configuration file is named, lowercased. Matched as
/// prefixes, so every extension and `jest.<suite>.config.js` form counts.
const RUNNER_CONFIG_FILES: [&str; 15] = [
    "jest.",
    ".jest",
    ".mocharc",
    "karma.",
    "ava.config.",
    "jasmine.",
    ".taprc",
    "playwright.",
    "cypress.",
    "wdio.",
    "web-test-runner.",
    "angular.json",
    "bunfig.toml",
    "deno.json",
    "project.json",
];
/// Manifest tables whose keys are package names.
const DEPENDENCY_TABLES: [&str; 4] = [
    "dependencies",
    "devDependencies",
    "peerDependencies",
    "optionalDependencies",
];
/// Top-level manifest keys that carry a runner's own configuration.
const RUNNER_CONFIG_KEYS: [&str; 5] = ["jest", "mocha", "ava", "tap", "c8"];

/// Whether a module specifier may be a test runner's own module. Any
/// `<name>:test` built-in, any specifier holding a runner word and any runner
/// admission reads (the npm package `test`) counts.
pub(crate) fn names_runner_module(specifier: &str) -> bool {
    specifier.contains(":test")
        || is_other_modelled_runner(specifier)
        || OTHER_RUNNER_WORDS
            .iter()
            .any(|word| specifier.contains(word))
}

/// A runner package other than Vitest that admission reads, by exact name.
fn is_other_modelled_runner(package: &str) -> bool {
    package != "vitest" && models_runner_source(package)
}

/// Whether a directory's manifest or files name a runner other than `own`
/// (`"vitest"` or `"jest"`).
pub(super) fn names_other_runner(workspace_root: &Path, directory: &Path, own: &str) -> bool {
    if holds_runner_config(directory, own) {
        return true;
    }
    let manifest = directory.join("package.json");
    match read_config_capped(workspace_root, &manifest) {
        Ok(text) => manifest_names_other_runner(&text, own),
        Err(_) => config_regular_file_present(workspace_root, &manifest),
    }
}

/// Whether a directory holds another runner's own configuration file. The
/// runner may be installed further up, so no manifest here has to name it. An
/// unreadable directory counts as holding one.
fn holds_runner_config(directory: &Path, own: &str) -> bool {
    let entries = match crate::analysis::committed_source::read_dir_at(directory) {
        Ok(entries) => entries,
        Err(error) => return error.kind() != std::io::ErrorKind::NotFound,
    };
    entries.into_iter().any(|entry| {
        entry.map_or(true, |entry| {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            (is_runner_config_name(&name) || name.starts_with("vitest."))
                && !name.trim_start_matches('.').starts_with(own)
                && !entry.file_type().is_ok_and(|kind| kind.is_dir())
        })
    })
}

pub(super) fn is_runner_config_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    RUNNER_CONFIG_FILES
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

/// Whether a script starts another runner under a wrapper's name, or names a
/// test path itself (`node test/m.test.js`), so it may run the file.
fn script_may_run_tests(command: &str) -> bool {
    let words: Vec<&str> = command.split_whitespace().collect();
    let spaced = words.join(" ");
    if RUNNER_WRAPPER_WORDS
        .iter()
        .any(|word| spaced.contains(word))
    {
        return true;
    }
    let is_test_directory =
        |segment: &str| matches!(segment, "test" | "tests" | "__tests__" | "spec" | "specs");
    let runs_files = |word: &str| matches!(word, "node" | "tsx" | "ts-node");
    words.iter().enumerate().any(|(index, word)| {
        let path = word.trim_matches(['"', '\'', ';', '(', ')']);
        path.contains(".test.")
            || path.contains(".spec.")
            || path.contains(".{test,spec}")
            || (path.contains('/') && path.split('/').any(is_test_directory))
            // `node test` runs the directory's entry file; `npm run test`
            // only names another script, which is read on its own.
            || (is_test_directory(path) && words[..index].iter().any(|word| runs_files(word)))
    })
}

/// Whether a `package.json` names a test runner other than `own`. An
/// unreadable shape counts as naming one.
pub(super) fn manifest_names_other_runner(text: &str, own: &str) -> bool {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return true;
    };
    let Some(manifest) = value.as_object() else {
        return true;
    };
    if RUNNER_CONFIG_KEYS
        .iter()
        .any(|key| *key != own && manifest.contains_key(*key))
    {
        return true;
    }
    let names_runner = |text: &str| {
        let text = text.replace(own, "");
        text.contains("vitest") || OTHER_RUNNER_WORDS.iter().any(|word| text.contains(word))
    };
    // `@jest/globals` is Jest's own package.
    let is_own = |name: &str| name == own || name.starts_with(&format!("@{own}/"));
    if let Some(scripts) = manifest.get("scripts") {
        let Some(scripts) = scripts.as_object() else {
            return true;
        };
        for command in scripts.values() {
            match command.as_str() {
                Some(command) if !names_runner(command) && !script_may_run_tests(command) => {}
                _ => return true,
            }
        }
    }
    for table in DEPENDENCY_TABLES {
        let Some(table) = manifest.get(table) else {
            continue;
        };
        let Some(table) = table.as_object() else {
            return true;
        };
        if table
            .keys()
            .any(|name| names_runner(name) || (!is_own(name) && is_other_modelled_runner(name)))
        {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests;
