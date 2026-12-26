//! Test files a runner config names (#17394).
//!
//! The adapter recognizes test files by convention (`discovery::is_test_file`).
//! A project can name its own test files instead:
//!
//! ```ts
//! // pkgs/tz/vitest.config.ts
//! export default defineConfig({ test: { include: ["src/**/tests.ts"] } });
//! ```
//!
//! Without this pass such a file was read as production code, so the code it
//! tests read a confident `no_static_path`. This pass reads the include
//! patterns once per analysis and returns the workspace files they add.
//!
//! Bounded, syntax-only and positive-only:
//!
//! - configs: `vitest.config.*`, `vite.config.*` and `jest.config.*` source
//!   files in the workspace. A `vitest.workspace.*` file adds nothing: its
//!   inline projects' patterns are relative to each project's own root, which
//!   this pass does not resolve, and the project configs it points at are
//!   read as configs of their own (#17705);
//! - an `include` beside `projects` or `workspace` in one `test` object is
//!   skipped: with projects listed, the root config is not itself a project
//!   unless a project names it, so its own `include` may not run. Inline
//!   projects in `projects` resolve against the root config's root, as the
//!   patterns here already do, and keep being read;
//! - keys: Vitest `include` directly inside a `test` object (so
//!   `coverage.include` and `typecheck.include` are not read), and Jest
//!   `testMatch`, at any depth;
//! - patterns: literal Vitest paths relative to the config, or Jest paths
//!   that can match an absolute test path: `<rootDir>/`, or a leading `**/`
//!   once a leading `./`, any `*/` segments and alternations are resolved
//!   (#18845). Both allow `**`, `*`, `?`, `{a,b}`, `[ab]` and the
//!   `?(a|b)` / `@(a|b)` extglobs. Any other pattern is skipped;
//! - a Vitest `dir` literal in the same `test` object narrows the patterns
//!   to that directory, as the runner does;
//! - a config whose matching cannot be bounded (an `exclude` in a `test`
//!   object, `testPathIgnorePatterns` or `testRegex`, a `root`, `rootDir` or
//!   `roots` that moves the base, a non-literal `dir`, a negated pattern, or a
//!   non-literal entry) adds nothing, so its files are read as before;
//! - so does a config that is composed from another one, because the other
//!   config may narrow what runs (#17866): an object spread (`...base`), an
//!   `extends` key, a `mergeConfig(..)` call anywhere, or patterns inside a
//!   call other than `defineConfig` / `defineProject` / `defineWorkspace`.
//!   `testNamePattern` and `modulePathIgnorePatterns` refuse at any depth;
//! - a `vite.config.*` beside a `vitest.config.*` is not read: Vitest uses
//!   the latter;
//! - a matched file must look like a test file (it calls `test(`, `it(` or
//!   `describe(`), so a broad pattern does not turn production code into
//!   tests. A matched file that only imports a test file (by a relative
//!   static or dynamic value import or re-export; type-only ones are
//!   erased and do not count) also counts: it re-runs that file's tests,
//!   as date-fns' `test.tp.ts` does under a module mock (#17404).
//!
//! An `errors.ts` that holds a `// THROWS` comment counts without a config: the
//! `check-dts` type checker reads it and nothing runs it (#21412). One that any
//! other workspace file may import stays product code.
//!
//! A pattern only adds test files. It never removes a file the conventions
//! already recognize.
//!
//! Diff mode and repo mode share this predicate (#17705): diff mode reads
//! from its workspace source cache, repo mode reads the configs and the
//! matched files it needs under the same per-file bound.

use super::offpath_mocks::import_specifiers;
use super::parse::parse_on_worker;
use super::paths::normalized_path;
use super::setup_file_mocks::{dir_contains, is_runner_config_source, join_normalized, parent_dir};
use super::source_type_for;
use crate::analysis::path_glob::path_glob_matches;
use oxc_ast::ast::{
    CallExpression, Expression, ObjectExpression, ObjectProperty, ObjectPropertyKind,
};
use oxc_parser::Parser;
use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// Patterns expanded from one config entry, at most.
const MAX_EXPANSIONS_PER_PATTERN: usize = 64;

/// Keys that hold test-file patterns.
const VITEST_INCLUDE_KEY: &str = "include";
const JEST_MATCH_KEY: &str = "testMatch";
/// Jest keys whose presence means a matched file may still not run, at any
/// depth.
const JEST_NARROWING_KEYS: [&str; 5] = [
    "testPathIgnorePatterns",
    "testRegex",
    "testNamePattern",
    "modulePathIgnorePatterns",
    "extends",
];
/// Calls that only wrap a config object, so patterns inside them still
/// belong to this config.
const CONFIG_WRAPPERS: [&str; 3] = ["defineConfig", "defineProject", "defineWorkspace"];
/// Vitest key, directly inside a `test` object, with the same effect.
const VITEST_NARROWING_KEY: &str = "exclude";
/// Keys that move the directory patterns are read against.
const BASE_KEYS: [&str; 3] = ["root", "rootDir", "roots"];
/// Vitest key that narrows a `test` object's scan to a directory.
const VITEST_DIR_KEY: &str = "dir";
/// Vitest keys, directly inside a `test` object, that list projects; the
/// root config's own `include` then may not run (#17705).
const VITEST_PROJECT_KEYS: [&str; 2] = ["projects", "workspace"];
/// Vitest workspace file stem; its entries are projects, not patterns.
const VITEST_WORKSPACE_STEM: &str = "vitest.workspace";

/// Workspace files (normalized, workspace-relative) that a runner config's
/// include patterns name and the conventions do not.
pub(crate) fn runner_included_test_files(
    workspace_files: &[PathBuf],
    sources: &HashMap<PathBuf, String>,
    is_convention_test: impl Fn(&Path) -> bool,
) -> BTreeSet<String> {
    runner_included_test_files_with(
        workspace_files,
        |file| {
            sources
                .get(file)
                .map(|source| Cow::Borrowed(source.as_str()))
        },
        is_convention_test,
    )
}

/// [`runner_included_test_files`] over a source reader. `source` is asked
/// for runner config files and for files a pattern matches, so repo mode reads
/// those few files. Only a workspace with a `check-dts` file reads the others,
/// to see that none imports it.
pub(crate) fn runner_included_test_files_with<'s>(
    workspace_files: &[PathBuf],
    mut source: impl FnMut(&Path) -> Option<Cow<'s, str>>,
    is_convention_test: impl Fn(&Path) -> bool,
) -> BTreeSet<String> {
    let mut out = pattern_test_files(workspace_files, &mut source, &is_convention_test);
    out.extend(check_dts_files(
        workspace_files,
        &mut source,
        &is_convention_test,
    ));
    out
}

/// Files with expected type errors that no other file imports (#21412).
fn check_dts_files<'s>(
    workspace_files: &[PathBuf],
    source: &mut impl FnMut(&Path) -> Option<Cow<'s, str>>,
    is_convention_test: &impl Fn(&Path) -> bool,
) -> BTreeSet<String> {
    let mut found: BTreeSet<String> = workspace_files
        .iter()
        .filter(|file| {
            is_check_dts_name(file)
                && !is_convention_test(file)
                && source(file).is_some_and(|source| expects_type_error(&source))
        })
        .map(|file| normalized_path(file))
        .collect();
    for file in workspace_files {
        if found.is_empty() {
            break;
        }
        // A file that cannot be read may import any of them.
        let Some(source) = source(file) else {
            return BTreeSet::new();
        };
        if !source.contains("errors") {
            continue;
        }
        let path = normalized_path(file);
        for specifier in import_specifiers(&source) {
            let last = specifier.rsplit('/').next().unwrap_or_default();
            if last.split('.').next() != Some("errors") {
                continue;
            }
            if specifier.starts_with('.') {
                found.retain(|errors| {
                    *errors == path
                        || !resolves_to_known_test(
                            parent_dir(&path),
                            &specifier,
                            &BTreeSet::from([errors.clone()]),
                        )
                });
            } else if specifier.contains('/') {
                // `@/errors` may name any of them.
                return BTreeSet::new();
            }
        }
    }
    found
}

/// The files a runner config's include patterns name.
fn pattern_test_files<'s>(
    workspace_files: &[PathBuf],
    source: &mut impl FnMut(&Path) -> Option<Cow<'s, str>>,
    is_convention_test: &impl Fn(&Path) -> bool,
) -> BTreeSet<String> {
    let mut patterns: Vec<(String, String)> = Vec::new();
    let vitest_config_dirs: BTreeSet<String> = workspace_files
        .iter()
        .filter(|file| is_config_named(file, "vitest.config"))
        .map(|file| parent_dir(&normalized_path(file)).to_string())
        .collect();
    for file in workspace_files {
        if !is_runner_config_source(file) || is_config_named(file, VITEST_WORKSPACE_STEM) {
            continue;
        }
        // Vitest reads `vitest.config.*` over a `vite.config.*` beside it.
        if is_config_named(file, "vite.config")
            && vitest_config_dirs.contains(parent_dir(&normalized_path(file)))
        {
            continue;
        }
        let Some(config) = source(file) else {
            continue;
        };
        if !config.contains(VITEST_INCLUDE_KEY) && !config.contains(JEST_MATCH_KEY) {
            continue;
        }
        let normalized = normalized_path(file);
        let config_dir = parent_dir(&normalized).to_string();
        for pattern in config_patterns(file, &config).unwrap_or_default() {
            patterns.push((config_dir.clone(), pattern));
        }
    }
    if patterns.is_empty() {
        return BTreeSet::new();
    }
    let mut out = BTreeSet::new();
    let mut matched_without_registration: Vec<(String, String)> = Vec::new();
    for file in workspace_files {
        if is_convention_test(file) || is_runner_config_source(file) {
            continue;
        }
        let normalized = normalized_path(file);
        let matched = patterns.iter().any(|(config_dir, pattern)| {
            if !dir_contains(config_dir, &normalized) {
                return false;
            }
            let relative = if config_dir.is_empty() {
                normalized.as_str()
            } else {
                normalized.get(config_dir.len() + 1..).unwrap_or_default()
            };
            path_glob_matches(pattern, relative)
        });
        if !matched {
            continue;
        }
        let Some(file_source) = source(file) else {
            continue;
        };
        if registers_tests(file, &file_source) {
            out.insert(normalized);
        } else {
            matched_without_registration.push((normalized, file_source.into_owned()));
        }
    }
    if matched_without_registration.is_empty() {
        return out;
    }
    // #17404: a matched file that registers nothing itself but imports a
    // test file re-runs that file's tests (date-fns `test.tp.ts` mocks the
    // implementation, then `await import("./test.ts")`). The imported file
    // must already be a test, by convention or by a registering match, so a
    // broad pattern still cannot turn production code into tests.
    let known_tests: BTreeSet<String> = workspace_files
        .iter()
        .filter(|file| is_convention_test(file))
        .map(|file| normalized_path(file))
        .chain(out.iter().cloned())
        .collect();
    for (normalized, file_source) in matched_without_registration {
        if imports_test_file(&normalized, &file_source, &known_tests) {
            out.insert(normalized);
        }
    }
    out
}

/// Whether `file` has the name `check-dts` gives a file of expected type
/// errors (#21412). Only such a file is read for its marker.
fn is_check_dts_name(file: &Path) -> bool {
    file.file_name()
        .is_some_and(|name| name == "errors.ts" || name == "errors.tsx")
}

/// Whether `source` marks a line that must not compile, as `check-dts` reads
/// it (`// THROWS Type 'string' is not assignable`). Such a file never runs.
fn expects_type_error(source: &str) -> bool {
    source
        .lines()
        .any(|line| line.trim_start().starts_with("// THROWS "))
}

/// Extensions tried, in order, for a relative import without one.
const IMPORT_EXTENSIONS: [&str; 8] = [".ts", ".tsx", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs"];

/// Whether `file` statically or dynamically imports, by a relative string
/// specifier, a file in `known_tests`. Bare package specifiers and computed
/// specifiers never count. A file that does not parse imports nothing.
fn imports_test_file(file: &str, source: &str, known_tests: &BTreeSet<String>) -> bool {
    if !source.contains("import") && !source.contains("export") {
        return false;
    }
    let specifiers = parse_on_worker(Path::new(file), source, |path, source, allocator| {
        use oxc_ast_visit::Visit;
        let ret = Parser::new(allocator, source, source_type_for(path)).parse();
        if !ret.errors.is_empty() {
            return Vec::new();
        }
        let mut finder = ImportFinder::default();
        finder.visit_program(&ret.program);
        finder.specifiers
    })
    .unwrap_or_default();
    let dir = parent_dir(file);
    specifiers
        .iter()
        .any(|specifier| resolves_to_known_test(dir, specifier, known_tests))
}

/// Whether a relative specifier from `dir` names a file in `known_tests`,
/// as written or with one of [`IMPORT_EXTENSIONS`] added.
fn resolves_to_known_test(dir: &str, specifier: &str, known_tests: &BTreeSet<String>) -> bool {
    if !(specifier.starts_with("./") || specifier.starts_with("../")) {
        return false;
    }
    let Some(joined) = join_normalized(dir, specifier) else {
        return false;
    };
    if known_tests.contains(&joined)
        || IMPORT_EXTENSIONS
            .iter()
            .any(|extension| known_tests.contains(&format!("{joined}{extension}")))
    {
        return true;
    }
    // ESM TypeScript writes the emitted extension (`./test.js` for
    // `test.ts`), so a written JS extension also tries its TS sources.
    ESM_EXTENSION_SOURCES.iter().any(|(written, sources)| {
        joined.strip_suffix(written).is_some_and(|stem| {
            sources
                .iter()
                .any(|source| known_tests.contains(&format!("{stem}{source}")))
        })
    })
}

/// Emitted JS extensions and the TS sources they stand for.
const ESM_EXTENSION_SOURCES: [(&str, &[&str]); 4] = [
    (".js", &[".ts", ".tsx"]),
    (".jsx", &[".tsx"]),
    (".mjs", &[".mts"]),
    (".cjs", &[".cts"]),
];

/// Relative and package specifiers of static imports, re-exports and
/// `import("...")` expressions with a string-literal source.
#[derive(Default)]
struct ImportFinder {
    specifiers: Vec<String>,
}

impl<'a> oxc_ast_visit::Visit<'a> for ImportFinder {
    // Type-only imports and re-exports are erased at compile time, so they do
    // not run the imported file and never make the importer a test.
    fn visit_import_declaration(&mut self, declaration: &oxc_ast::ast::ImportDeclaration<'a>) {
        // `import { type A } from` with only inline type specifiers is
        // erased too; a bare side-effect import (`import './x'`) is kept.
        let only_type_specifiers = declaration.specifiers.as_ref().is_some_and(|specifiers| {
            !specifiers.is_empty()
                && specifiers.iter().all(|specifier| {
                    matches!(
                        specifier,
                        oxc_ast::ast::ImportDeclarationSpecifier::ImportSpecifier(named)
                            if named.import_kind.is_type()
                    )
                })
        });
        if !declaration.import_kind.is_type() && !only_type_specifiers {
            self.specifiers
                .push(declaration.source.value.as_str().to_string());
        }
    }

    fn visit_export_all_declaration(
        &mut self,
        declaration: &oxc_ast::ast::ExportAllDeclaration<'a>,
    ) {
        if !declaration.export_kind.is_type() {
            self.specifiers
                .push(declaration.source.value.as_str().to_string());
        }
    }

    fn visit_export_named_declaration(
        &mut self,
        declaration: &oxc_ast::ast::ExportNamedDeclaration<'a>,
    ) {
        if let Some(source) = &declaration.source
            && !declaration.export_kind.is_type()
        {
            self.specifiers.push(source.value.as_str().to_string());
        }
        oxc_ast_visit::walk::walk_export_named_declaration(self, declaration);
    }

    fn visit_import_expression(&mut self, expression: &oxc_ast::ast::ImportExpression<'a>) {
        if let Expression::StringLiteral(literal) = &expression.source {
            self.specifiers.push(literal.value.as_str().to_string());
        }
        oxc_ast_visit::walk::walk_import_expression(self, expression);
    }
}

/// Whether `file` is `<stem>.<extension>` (`vite.config.ts` for
/// `vite.config`).
fn is_config_named(file: &Path, stem: &str) -> bool {
    is_runner_config_source(file)
        && file
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_prefix(stem))
            .is_some_and(|rest| rest.starts_with('.'))
}

/// Shape gate: the file calls a test registration function. Read from the
/// syntax tree, so the name must be the root of a call's callee: `it(`,
/// `test.each(`, ``test.each` `` or `describe.only(` count, while `split(`,
/// `x.it(`, a declaration `function test(`, and `test(` inside a string or a
/// comment do not, so a broad include pattern cannot turn production code
/// into tests. A file that does not parse is not read as a test.
fn registers_tests(file: &Path, source: &str) -> bool {
    if !REGISTRATION_NAMES.iter().any(|name| source.contains(name)) {
        return false;
    }
    parse_on_worker(file, source, |file, source, allocator| {
        use oxc_ast_visit::Visit;
        let ret = Parser::new(allocator, source, source_type_for(file)).parse();
        if !ret.errors.is_empty() {
            return false;
        }
        let mut finder = RegistrationFinder::default();
        finder.visit_program(&ret.program);
        finder.found
    })
    .unwrap_or(false)
}

/// Test registration functions.
const REGISTRATION_NAMES: [&str; 3] = ["test", "it", "describe"];

#[derive(Default)]
struct RegistrationFinder {
    found: bool,
}

impl<'a> oxc_ast_visit::Visit<'a> for RegistrationFinder {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if registration_root(&call.callee).is_some() {
            self.found = true;
            return;
        }
        oxc_ast_visit::walk::walk_call_expression(self, call);
    }

    fn visit_tagged_template_expression(
        &mut self,
        tagged: &oxc_ast::ast::TaggedTemplateExpression<'a>,
    ) {
        // A tagged template registers only through a member (`test.each`).
        if registration_root(&tagged.tag).is_some_and(|hopped| hopped) {
            self.found = true;
            return;
        }
        oxc_ast_visit::walk::walk_tagged_template_expression(self, tagged);
    }
}

/// `Some(hopped)` when `callee` is a registration name followed by static
/// member hops (`it`, `test.each`, `describe.skip.each`); `hopped` says
/// whether there was at least one hop.
fn registration_root(callee: &Expression<'_>) -> Option<bool> {
    match callee.get_inner_expression() {
        Expression::Identifier(identifier) => REGISTRATION_NAMES
            .contains(&identifier.name.as_str())
            .then_some(false),
        Expression::StaticMemberExpression(member) => {
            registration_root(&member.object).map(|_| true)
        }
        _ => None,
    }
}

/// Expanded include patterns of one config source, relative to its
/// directory. `None` when it does not parse or its matching cannot be bounded.
fn config_patterns(file: &Path, source: &str) -> Option<Vec<String>> {
    parse_on_worker(file, source, |file, source, allocator| {
        use oxc_ast_visit::Visit;
        let ret = Parser::new(allocator, source, source_type_for(file)).parse();
        if !ret.errors.is_empty() {
            return None;
        }
        let mut reader = IncludeReader::default();
        reader.visit_program(&ret.program);
        if reader.refused {
            return None;
        }
        Some(reader.patterns)
    })
    .ok()
    .flatten()
}

#[derive(Default)]
struct IncludeReader {
    /// Expanded patterns relative to this config's directory.
    patterns: Vec<String>,
    /// `dir` of each enclosing `test` object.
    dirs: Vec<String>,
    /// Whether each enclosing `test` object lists projects (#17705).
    lists_projects: Vec<bool>,
    /// Depth of enclosing `test` object values (Vitest).
    in_test_object: usize,
    /// A narrowing key or a non-literal pattern: the config adds nothing.
    refused: bool,
    /// Enclosing calls: `true` for a config wrapper such as `defineConfig`.
    calls: Vec<bool>,
}

impl<'a> oxc_ast_visit::Visit<'a> for IncludeReader {
    fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
        let key = if property.computed {
            None
        } else {
            property.key.static_name()
        };
        let key = key.as_deref();
        if key.is_some_and(|key| JEST_NARROWING_KEYS.contains(&key) || BASE_KEYS.contains(&key))
            || (key == Some(VITEST_NARROWING_KEY) && self.in_test_object > 0)
        {
            self.refused = true;
            return;
        }
        let vitest_include = key == Some(VITEST_INCLUDE_KEY) && self.in_test_object > 0;
        // The root config's own `include` beside listed projects may not run:
        // skip it, but keep reading the inline projects beside it.
        if vitest_include && self.lists_projects.last().copied().unwrap_or(false) {
            return;
        }
        if vitest_include || key == Some(JEST_MATCH_KEY) {
            // Patterns handed to another call (`merge(base, { .. })`) are
            // combined with a config this reader does not see.
            if self.calls.iter().any(|wrapper| !wrapper) {
                self.refused = true;
                return;
            }
            // A pattern list must be literal: a variable or a call could
            // hold anything.
            if self
                .read_patterns(&property.value, key == Some(JEST_MATCH_KEY))
                .is_none()
            {
                self.refused = true;
            }
            return;
        }
        if key == Some("test") {
            // Only `include` directly inside this object is a test pattern:
            // `test.coverage.include` and `test.typecheck.include` are not.
            let Some(dir) = test_object_dir(&property.value) else {
                self.refused = true;
                return;
            };
            self.dirs.push(dir);
            self.lists_projects
                .push(test_object_lists_projects(&property.value));
            self.in_test_object += 1;
            self.visit_expression(&property.value);
            self.in_test_object -= 1;
            self.lists_projects.pop();
            self.dirs.pop();
            return;
        }
        let saved = self.in_test_object;
        self.in_test_object = 0;
        oxc_ast_visit::walk::walk_object_property(self, property);
        self.in_test_object = saved;
    }

    fn visit_object_expression(&mut self, object: &ObjectExpression<'a>) {
        // `{ ...base, test }`: the spread config may narrow what runs.
        if object
            .properties
            .iter()
            .any(|property| matches!(property, ObjectPropertyKind::SpreadProperty(_)))
        {
            self.refused = true;
            return;
        }
        oxc_ast_visit::walk::walk_object_expression(self, object);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let name = match call.callee.get_inner_expression() {
            Expression::Identifier(identifier) => Some(identifier.name.as_str()),
            Expression::StaticMemberExpression(member) => Some(member.property.name.as_str()),
            _ => None,
        };
        if name == Some("mergeConfig") {
            self.refused = true;
            return;
        }
        self.calls
            .push(name.is_some_and(|name| CONFIG_WRAPPERS.contains(&name)));
        oxc_ast_visit::walk::walk_call_expression(self, call);
        self.calls.pop();
    }
}

impl IncludeReader {
    fn read_patterns(&mut self, value: &Expression<'_>, jest: bool) -> Option<()> {
        use oxc_ast::ast::ArrayExpressionElement;
        let Expression::ArrayExpression(array) = value.get_inner_expression() else {
            return None;
        };
        let dir = self.dirs.last().map_or("", String::as_str);
        for element in &array.elements {
            let raw = match element {
                ArrayExpressionElement::StringLiteral(literal) => literal.value.as_str(),
                ArrayExpressionElement::TemplateLiteral(template) => {
                    template.single_quasi()?.as_str()
                }
                _ => return None,
            };
            // Validate every entry first. In particular, dropping a negation
            // could make a different, positive pattern credit an excluded file.
            let expanded = if jest {
                jest_patterns(raw)?
            } else {
                expand_pattern(raw)?
            };
            for pattern in expanded {
                self.patterns.push(if dir.is_empty() {
                    pattern
                } else {
                    format!("{dir}/{pattern}")
                });
            }
        }
        Some(())
    }
}

/// The normalized `dir` literal directly inside a `test` object value (`""`
/// when it has none). `None` when `dir` is not a literal or leaves the
/// config directory.
fn test_object_dir(value: &oxc_ast::ast::Expression<'_>) -> Option<String> {
    let Expression::ObjectExpression(object) = value.get_inner_expression() else {
        return Some(String::new());
    };
    for property in &object.properties {
        let ObjectPropertyKind::ObjectProperty(property) = property else {
            continue;
        };
        if property.computed || property.key.static_name().as_deref() != Some(VITEST_DIR_KEY) {
            continue;
        }
        let Expression::StringLiteral(literal) = property.value.get_inner_expression() else {
            return None;
        };
        let dir = literal.value.as_str();
        if dir.starts_with(['/', '\\']) || dir.contains("..") {
            return None;
        }
        return join_normalized("", dir);
    }
    Some(String::new())
}

/// Whether a `test` object value has a `projects` or `workspace` key.
fn test_object_lists_projects(value: &Expression<'_>) -> bool {
    let Expression::ObjectExpression(object) = value.get_inner_expression() else {
        return false;
    };
    object.properties.iter().any(|property| {
        let ObjectPropertyKind::ObjectProperty(property) = property else {
            return false;
        };
        !property.computed
            && property
                .key
                .static_name()
                .is_some_and(|key| VITEST_PROJECT_KEYS.contains(&key.as_ref()))
    })
}

/// The plain `**` / `*` / `?` globs one config pattern stands for, relative
/// to the config directory. `None` when the pattern uses syntax this reader
/// does not expand (negation, `+(`/`*(`/`!(` extglobs, a negated class, an
/// absolute path or one that leaves the config directory) or expands past
/// [`MAX_EXPANSIONS_PER_PATTERN`].
pub(crate) fn expand_pattern(raw: &str) -> Option<Vec<String>> {
    let pattern = raw.strip_prefix("<rootDir>/").unwrap_or(raw);
    let pattern = pattern.strip_prefix("./").unwrap_or(pattern);
    if pattern.is_empty()
        || pattern.starts_with(['!', '/', '\\'])
        || pattern.contains("..")
        || pattern.contains(['\\', '<'])
        || ["+(", "*(", "!(", "[!", "[^"]
            .iter()
            .any(|marker| pattern.contains(marker))
    {
        return None;
    }
    let mut out = Vec::new();
    expand_into(pattern, &mut out)?;
    let out: Vec<String> = out
        .into_iter()
        .map(|expanded| join_normalized("", &expanded))
        .collect::<Option<_>>()?;
    Some(out)
}

/// The globs one Jest `testMatch` entry stands for (#18845). Jest tests the
/// absolute filename, so a `<rootDir>/` entry keeps every expansion, and any
/// other entry keeps only the expansions that are `**` or whose leading
/// globstar (after at most two `*/` segments) reaches past the directories
/// above the config. A leading
/// `./` is dropped first, as Jest's matcher does. An expansion that still
/// holds `//` or `/./` matches no absolute path. `None` when
/// [`expand_pattern`] refuses the entry.
fn jest_patterns(raw: &str) -> Option<Vec<String>> {
    /// Leading `*/` segments that any absolute checkout path satisfies.
    const MAX_LEADING_STAR_SEGMENTS: usize = 2;
    let validated = expand_pattern(raw)?;
    if raw.starts_with("<rootDir>/") {
        return Some(validated);
    }
    let mut written = Vec::new();
    expand_into(raw.strip_prefix("./").unwrap_or(raw), &mut written)?;
    Some(
        written
            .iter()
            .filter(|pattern| !pattern.contains("//") && !pattern.contains("/./"))
            .filter_map(|pattern| {
                // Each leading `*/` asks for one more directory above the
                // file. Two hold for any checkout below `/` (the empty part
                // before the leading slash, then the directory holding the
                // checkout); a longer run depends on where the checkout
                // lives, which is unknown here, so it stays unread.
                let mut tail = pattern.as_str();
                let mut leading = 0;
                while let Some(rest) = tail.strip_prefix("*/") {
                    tail = rest;
                    leading += 1;
                }
                (leading <= MAX_LEADING_STAR_SEGMENTS && (tail == "**" || tail.starts_with("**/")))
                    .then(|| tail.to_string())
            })
            .collect(),
    )
}

/// Expand the first alternation group of `pattern` and recurse.
fn expand_into(pattern: &str, out: &mut Vec<String>) -> Option<()> {
    let Some(group) = first_group(pattern)? else {
        if out.len() >= MAX_EXPANSIONS_PER_PATTERN {
            return None;
        }
        out.push(pattern.to_string());
        return Some(());
    };
    let prefix = pattern.get(..group.start)?;
    let suffix = pattern.get(group.close + 1..)?;
    for alternative in group.alternatives {
        expand_into(&format!("{prefix}{alternative}{suffix}"), out)?;
    }
    Some(())
}

/// One alternation group of a pattern.
struct Group {
    /// Byte index of the opener.
    start: usize,
    /// Byte index of the closer.
    close: usize,
    /// The texts the group stands for.
    alternatives: Vec<String>,
}

/// The first `{a,b}`, `[ab]`, `?(a|b)` or `@(a|b)` group. `Some(None)` when
/// the pattern has no group; `None` when a group is malformed or nested.
fn first_group(pattern: &str) -> Option<Option<Group>> {
    let bytes = pattern.as_bytes();
    for (index, byte) in bytes.iter().enumerate() {
        let (open_len, close_byte, separator, optional) = match byte {
            b'{' => (1, b'}', b',', false),
            b'[' => (1, b']', 0, false),
            b'?' | b'@' if bytes.get(index + 1) == Some(&b'(') => (2, b')', b'|', *byte == b'?'),
            _ => continue,
        };
        let body_start = index + open_len;
        let close = body_start + pattern.get(body_start..)?.find(close_byte as char)?;
        let body = pattern.get(body_start..close)?;
        if body.contains(['{', '[', '(', ')']) {
            return None;
        }
        let mut alternatives: Vec<String> = if separator == 0 {
            class_members(body)?
        } else {
            body.split(separator as char).map(str::to_string).collect()
        };
        if optional {
            alternatives.insert(0, String::new());
        }
        if alternatives.is_empty() {
            return None;
        }
        return Some(Some(Group {
            start: index,
            close,
            alternatives,
        }));
    }
    Some(None)
}

/// The characters a `[...]` class lists, with `a-z` ranges. `None` for an
/// empty class or a range wider than 26 characters.
fn class_members(body: &str) -> Option<Vec<String>> {
    let mut chars = body.chars().peekable();
    let mut out = Vec::new();
    while let Some(first) = chars.next() {
        if chars.peek() == Some(&'-') {
            chars.next();
            let last = chars.next()?;
            if last < first || (last as u32) - (first as u32) > 26 {
                return None;
            }
            out.extend((first..=last).map(String::from));
        } else {
            out.push(first.to_string());
        }
    }
    (!out.is_empty()).then_some(out)
}
