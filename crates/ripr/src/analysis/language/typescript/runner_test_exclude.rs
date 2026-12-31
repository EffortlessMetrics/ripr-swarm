//! Name-only test files a Jest config excludes (#17556).
//!
//! The adapter recognizes test files by convention
//! (`discovery::is_test_file`). A file named `test.js` matches the
//! Node-style name convention, but a project can name its own tests:
//!
//! ```js
//! // jest.config.js
//! module.exports = { testMatch: ['**/__tests__/**/*.js'] };
//! // src/scripts/test.js is a CLI script that a __tests__ test requires.
//! ```
//!
//! Jest never runs `src/scripts/test.js` as a test there, but the adapter
//! skipped its edits as test edits and reported a complete zero. This pass
//! returns the files the conventions call tests and a statically readable
//! Jest config excludes, so they are read as production code.
//!
//! Bounded, syntax-only and fail-closed (a refusal keeps a file a test):
//!
//! - candidates are name-only tests: the file stem matches a test
//!   convention, no directory component does (`test/`, `__tests__/`), and
//!   the source shows no test shape (no `test(` / `it(` / `describe(` style
//!   call, no `expect(` call, no test-library import);
//! - configs are `jest.config.{js,ts,mjs,cjs,mts,cts,json}` and the `jest`
//!   key of a `package.json`, in every directory from the file up to the
//!   workspace root. Every config found must exclude the file, and at least
//!   one must exist;
//! - a JS/TS config is read only when its export is an object literal (or a
//!   top-level `const` bound to one) whose `testMatch` is a literal array.
//!   `testRegex`, `projects`, `preset`, `rootDir`, a spread, a computed key,
//!   a non-literal `testMatch`, or a later `x.testMatch` / `x.testRegex`
//!   write refuses the config;
//! - a config without `testMatch` uses Jest's defaults, which match
//!   `test.js`, so it excludes nothing;
//! - a `package.json` script that runs `jest` with `--config` / `-c`,
//!   `--testMatch`, `--testRegex`, `--projects`, `--rootDir`, `--roots`,
//!   `--testPathIgnorePatterns`, `--modulePathIgnorePatterns` or `--preset`,
//!   two configs in one directory, a `package.json` that runs `jest` in a
//!   directory without a config (Jest's defaults), or another `jest*config*`
//!   file in the workspace refuses;
//! - a pattern is matched only when it starts with `**/` (against the
//!   absolute path, as Jest does, in each spelling of it) or `<rootDir>/`
//!   (against the config-relative path). Any other pattern, an escape, or a
//!   group that spans `/` counts as matching every file. `{..}`, `[..]` and
//!   extglob groups expand to plain globs whose union is a superset of
//!   Jest's match, so "matches no pattern" is never wrong. A negated
//!   pattern is ignored, which also only widens the match; a `testMatch`
//!   of only negations matches everything they leave, so it is refused.
//!
//! A file that matches any configured pattern stays a test.

use super::bounded_read::{config_regular_file_present, read_config_capped};
use super::discovery::is_name_only_test_file;
use super::parse::parse_on_worker;
use super::paths::normalized_path;
use super::source_type_for;
use crate::analysis::path_glob::path_glob_matches;
use oxc_ast::ast::{
    ArrayExpressionElement, AssignmentTarget, Declaration, ExportDefaultDeclarationKind,
    Expression, ObjectExpression, ObjectPropertyKind, PropertyKind, Statement,
};
use oxc_parser::Parser;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// Jest config file names Jest itself looks for.
pub(super) const JEST_CONFIG_EXTENSIONS: [&str; 7] =
    ["js", "ts", "mjs", "cjs", "mts", "cts", "json"];
/// Config keys whose presence means this reader cannot bound the run.
const REFUSED_KEYS: [&str; 4] = ["testRegex", "projects", "preset", "rootDir"];
/// Jest CLI flags that change which files are tests.
const REFUSED_FLAGS: [&str; 14] = [
    "--config",
    "--testMatch",
    "--test-match",
    "--testRegex",
    "--test-regex",
    "--projects",
    "--rootDir",
    "--root-dir",
    "--roots",
    "--testPathIgnorePatterns",
    "--test-path-ignore-patterns",
    "--modulePathIgnorePatterns",
    "--module-path-ignore-patterns",
    "--preset",
];
/// Jest's default `testMatch`.
const JEST_DEFAULT_TEST_MATCH: [&str; 2] = [
    "**/__tests__/**/*.?([mc])[jt]s?(x)",
    "**/?(*.)+(spec|test).?([mc])[jt]s?(x)",
];
/// Calls that register or assert tests in a file.
const TEST_CALL_NAMES: [&str; 13] = [
    "test",
    "it",
    "describe",
    "suite",
    "specify",
    "context",
    "bench",
    "xit",
    "xtest",
    "xdescribe",
    "fit",
    "fdescribe",
    "expect",
];
/// Namespaced registrations other runners use (`Deno.test(`,
/// `QUnit.module(`): a file that mixes runners can carry a Jest-excluded
/// test name and still be another runner's test.
const NAMESPACED_TEST_CALLS: [&str; 4] = ["Deno.test", "QUnit.test", "QUnit.module", "Bun.test"];
/// Module specifiers that mark a file as test code.
const TEST_MODULES: [&str; 19] = [
    "node:test",
    "tap",
    "tape",
    "ava",
    "uvu",
    "ubqtest",
    "@japa/runner",
    "zora",
    "vitest",
    "mocha",
    "chai",
    "expect",
    "assert",
    "node:assert",
    "assert/strict",
    "node:assert/strict",
    "bun:test",
    "@jest/globals",
    "qunit",
];
/// Module specifier prefixes that mark a file as test code.
const TEST_MODULE_PREFIXES: [&str; 6] = [
    "@testing-library/",
    "@playwright/test",
    "@vitest/",
    "@std/testing",
    "@std/assert",
    "jsr:@std/",
];

/// What the Jest configuration of one directory says.
#[derive(Clone, Debug, PartialEq, Eq)]
enum DirJest {
    /// No Jest config and no `jest` script here.
    Silent,
    /// One readable config: its `testMatch` patterns.
    Patterns(Vec<String>),
    /// Something here this reader cannot bound.
    Refused,
}

/// Workspace files (normalized, workspace-relative) that the conventions
/// read as tests only by name and every statically readable Jest config on
/// their path excludes.
pub(crate) fn jest_excluded_name_only_tests(
    root: &Path,
    workspace_files: &[PathBuf],
    sources: &HashMap<PathBuf, String>,
) -> BTreeSet<String> {
    let candidates: Vec<&PathBuf> = workspace_files
        .iter()
        .filter(|file| is_name_only_runtime_test_file(file))
        .filter(|file| {
            sources
                .get(*file)
                .is_some_and(|source| !looks_like_test_source(source))
        })
        .collect();
    if candidates.is_empty()
        || workspace_files
            .iter()
            .any(|file| is_extra_jest_config(file))
    {
        return BTreeSet::new();
    }
    let absolute_roots = absolute_root_spellings(root);
    let mut dirs: BTreeMap<String, DirJest> = BTreeMap::new();
    let mut out = BTreeSet::new();
    for file in candidates {
        let normalized = normalized_path(file);
        let mut verdicts = Vec::new();
        let mut dir = parent_dir(&normalized);
        loop {
            let verdict = dirs
                .entry(dir.to_string())
                .or_insert_with(|| dir_jest(root, dir))
                .clone();
            verdicts.push((dir.to_string(), verdict));
            if dir.is_empty() {
                break;
            }
            dir = parent_dir(dir);
        }
        let mut configured = false;
        let excluded = verdicts.iter().all(|(config_dir, verdict)| match verdict {
            DirJest::Silent => true,
            DirJest::Refused => false,
            DirJest::Patterns(patterns) => {
                configured = true;
                !patterns.iter().any(|pattern| {
                    pattern_may_match(pattern, config_dir, &normalized, &absolute_roots)
                })
            }
        });
        if excluded && configured {
            out.insert(normalized);
        }
    }
    out
}

/// Whether the source shows a test shape: a registration or `expect` call,
/// or an import of a test library. Broad on purpose: a match keeps the file
/// a test.
pub(crate) fn looks_like_test_source(source: &str) -> bool {
    TEST_CALL_NAMES.iter().any(|name| call_at(source, name))
        || NAMESPACED_TEST_CALLS
            .iter()
            .any(|name| call_at(source, name))
        || TEST_MODULES.iter().any(|module| {
            source.contains(&format!("'{module}'"))
                || source.contains(&format!("\"{module}\""))
                || source.contains(&format!("`{module}`"))
        })
        || TEST_MODULE_PREFIXES.iter().any(|prefix| {
            source.contains(&format!("'{prefix}"))
                || source.contains(&format!("\"{prefix}"))
                || source.contains(&format!("`{prefix}"))
        })
}

/// `name` stands alone at a call position: `it(`, `test.each(`,
/// ``it.each` ``. A preceding identifier character or `.` (`regex.test(`)
/// does not count.
fn call_at(source: &str, name: &str) -> bool {
    let is_ident = |c: char| crate::analysis::is_name_letter(c) || c == '_' || c == '$';
    source.match_indices(name).any(|(at, _)| {
        if source[..at]
            .chars()
            .next_back()
            .is_some_and(|c| is_ident(c) || c == '.')
        {
            return false;
        }
        let mut rest = &source[at + name.len()..];
        let mut hopped = false;
        while let Some(tail) = rest.strip_prefix('.') {
            let len: usize = tail
                .chars()
                .take_while(|c| is_ident(*c))
                .map(char::len_utf8)
                .sum();
            if len == 0 {
                return false;
            }
            rest = &tail[len..];
            hopped = true;
        }
        if rest.chars().next().is_some_and(is_ident) {
            return false;
        }
        let rest = rest.trim_start();
        rest.starts_with('(') || (hopped && rest.starts_with('`'))
    })
}

/// A file the conventions read as a runtime test by its name alone: not a
/// directory-convention test and not a type test. Only these can be
/// reclassified by a Jest config, so only these may carry the name-only
/// limitation whose recovery points at `testMatch`.
pub(crate) fn is_name_only_runtime_test_file(file: &Path) -> bool {
    is_name_only_test_file(file) && !is_type_test_file(file)
}

/// A `tsd`/`vitest --typecheck` type test (`*.test-d.ts`). Its assertions
/// are type-level calls `looks_like_test_source` does not read, and Jest's
/// config never decides whether it is a test, so it is never reclassified.
pub(crate) fn is_type_test_file(file: &Path) -> bool {
    file.file_stem()
        .and_then(|stem| stem.to_str())
        .is_some_and(|stem| stem.ends_with(".test-d") || stem.ends_with(".spec-d"))
}

/// A `jest*config*` source other than `jest.config.<ext>`: a config only a
/// `--config` flag (perhaps outside any manifest) selects.
pub(super) fn is_extra_jest_config(file: &Path) -> bool {
    let Some(name) = file.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    name.starts_with("jest") && name.contains("config") && !is_jest_config_name(name)
}

fn is_jest_config_name(name: &str) -> bool {
    name.strip_prefix("jest.config.")
        .is_some_and(|extension| JEST_CONFIG_EXTENSIONS.contains(&extension))
}

/// The directory part of a normalized workspace-relative path (`""` at the
/// root).
fn parent_dir(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// The Jest configuration of one workspace-relative directory.
fn dir_jest(root: &Path, dir: &str) -> DirJest {
    let base = root.join(dir);
    let mut configs: Vec<Option<Vec<String>>> = Vec::new();
    for extension in JEST_CONFIG_EXTENSIONS {
        let path = base.join(format!("jest.config.{extension}"));
        if !config_regular_file_present(root, &path) {
            continue;
        }
        let Ok(text) = read_config_capped(root, &path) else {
            return DirJest::Refused;
        };
        configs.push(if extension == "json" {
            serde_json::from_str::<serde_json::Value>(&text)
                .ok()
                .and_then(|value| json_config_patterns(&value))
        } else {
            js_config_patterns(&path, &text)
        });
    }
    let manifest = base.join("package.json");
    let mut runs_jest = false;
    if config_regular_file_present(root, &manifest) {
        let Some(value) = read_config_capped(root, &manifest)
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        else {
            return DirJest::Refused;
        };
        if let Some(scripts) = value.get("scripts").and_then(|value| value.as_object()) {
            for script in scripts.values() {
                let Some(script) = script.as_str() else {
                    return DirJest::Refused;
                };
                match jest_script(script) {
                    JestScript::None => {}
                    JestScript::Plain => runs_jest = true,
                    JestScript::Refused => return DirJest::Refused,
                }
            }
        }
        if let Some(config) = value.get("jest") {
            configs.push(json_config_patterns(config));
        }
    }
    match configs.as_slice() {
        [] if runs_jest => DirJest::Refused,
        [] => DirJest::Silent,
        // An empty `testMatch` is left to Jest's own reading. A list of only
        // negations matches every path none of them removes (Jest's glob
        // matcher), so it cannot exclude a file and is refused.
        [Some(patterns)] if patterns.iter().any(|pattern| !pattern.starts_with('!')) => {
            DirJest::Patterns(patterns.clone())
        }
        _ => DirJest::Refused,
    }
}

pub(super) enum JestScript {
    None,
    Plain,
    Refused,
}

/// Whether a `package.json` script runs `jest`, and with a flag that changes
/// which files are tests.
pub(super) fn jest_script(script: &str) -> JestScript {
    let tokens: Vec<&str> = script
        .split(|c: char| c.is_whitespace() || matches!(c, '&' | '|' | ';' | '(' | ')'))
        .filter(|token| !token.is_empty())
        .collect();
    if !tokens.iter().any(|token| {
        *token == "jest"
            || ["/jest", "/jest.js", "/jest.cjs", "/jest.mjs"]
                .iter()
                .any(|bin| token.ends_with(bin))
    }) {
        return JestScript::None;
    }
    // A shell removes quotes, escapes and expansions before Jest reads its
    // argv; this splitter does not, so `jest "--config=ci.json"` would hide
    // its flag. Any such character in a Jest script refuses it (Devin on
    // #18252).
    if script
        .chars()
        .any(|c| matches!(c, '"' | '\'' | '`' | '\\' | '$'))
    {
        return JestScript::Refused;
    }
    if tokens.iter().any(|token| {
        *token == "-c"
            || REFUSED_FLAGS.iter().any(|flag| {
                token
                    .strip_prefix(flag)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('='))
            })
    }) {
        return JestScript::Refused;
    }
    JestScript::Plain
}

/// `testMatch` of a JSON config object (Jest's defaults without one).
/// `None` when this reader cannot bound it.
fn json_config_patterns(config: &serde_json::Value) -> Option<Vec<String>> {
    let object = config.as_object()?;
    if REFUSED_KEYS.iter().any(|key| object.contains_key(*key)) {
        return None;
    }
    match object.get("testMatch") {
        None => Some(default_patterns()),
        Some(serde_json::Value::String(pattern)) => Some(vec![pattern.clone()]),
        Some(serde_json::Value::Array(items)) => items
            .iter()
            .map(|item| item.as_str().map(str::to_string))
            .collect(),
        Some(_) => None,
    }
}

pub(super) fn default_patterns() -> Vec<String> {
    JEST_DEFAULT_TEST_MATCH
        .iter()
        .map(|pattern| (*pattern).to_string())
        .collect()
}

/// `testMatch` of a JS/TS config source. `None` when it does not parse or
/// this reader cannot bound it.
fn js_config_patterns(file: &Path, source: &str) -> Option<Vec<String>> {
    read_exported_config(file, source, &["testMatch", "testRegex"], object_patterns)
}

/// Reads the one object literal a JS/TS Jest config exports. `None` when it
/// does not parse, exports anything else, or accesses one of `keys` as a
/// member anywhere, which may rewrite the exported object.
pub(super) fn read_exported_config<T: Send + 'static>(
    file: &Path,
    source: &str,
    keys: &'static [&'static str],
    read: fn(&ObjectExpression<'_>) -> Option<T>,
) -> Option<T> {
    let file = file.to_path_buf();
    parse_on_worker(&file, source, move |file, source, allocator| {
        let ret = Parser::new(allocator, source, source_type_for(file)).parse();
        if !ret.errors.is_empty() {
            return None;
        }
        let mut writes = MemberWrites {
            keys,
            found: false,
            references: Vec::new(),
        };
        oxc_ast_visit::Visit::visit_program(&mut writes, &ret.program);
        if writes.found {
            return None;
        }
        let mut exported: Option<&Expression<'_>> = None;
        let mut exports = 0usize;
        for statement in &ret.program.body {
            match statement {
                Statement::ExpressionStatement(statement) => {
                    if let Expression::AssignmentExpression(assignment) = &statement.expression
                        && is_module_exports(&assignment.left)
                    {
                        exports += 1;
                        exported = Some(&assignment.right);
                    }
                }
                Statement::ExportDefaultDeclaration(declaration) => {
                    exports += 1;
                    exported = declaration.declaration.as_expression();
                    if matches!(
                        declaration.declaration,
                        ExportDefaultDeclarationKind::FunctionDeclaration(_)
                            | ExportDefaultDeclarationKind::ClassDeclaration(_)
                    ) {
                        return None;
                    }
                }
                _ => {}
            }
        }
        if exports != 1 {
            return None;
        }
        let object = match exported?.get_inner_expression() {
            Expression::ObjectExpression(object) => object,
            // The export must be the binding's only use: anything else
            // (`Object.assign(config, {testMatch})`, `patch([config])`) may
            // rewrite it (Devin on #18252).
            Expression::Identifier(identifier)
                if writes
                    .references
                    .iter()
                    .filter(|name| *name == identifier.name.as_str())
                    .count()
                    != 1 =>
            {
                return None;
            }
            Expression::Identifier(identifier) => {
                top_level_const_object(&ret.program.body, identifier.name.as_str())?
            }
            _ => return None,
        };
        read(object)
    })
    .ok()
    .flatten()
}

/// `module.exports` as an assignment target.
fn is_module_exports(target: &AssignmentTarget<'_>) -> bool {
    let AssignmentTarget::StaticMemberExpression(member) = target else {
        return false;
    };
    member.property.name == "exports"
        && matches!(&member.object, Expression::Identifier(object) if object.name == "module")
}

/// The object literal a top-level `const name = { .. }` binds.
fn top_level_const_object<'b, 'a>(
    body: &'b [Statement<'a>],
    name: &str,
) -> Option<&'b ObjectExpression<'a>> {
    let mut found = None;
    for statement in body {
        let declaration = match statement {
            Statement::VariableDeclaration(declaration) => declaration,
            Statement::ExportNamedDeclaration(export) => match &export.declaration {
                Some(Declaration::VariableDeclaration(declaration)) => declaration,
                _ => continue,
            },
            _ => continue,
        };
        for declarator in &declaration.declarations {
            if declarator.id.get_identifier_name().as_deref() != Some(name) {
                continue;
            }
            if !declaration.kind.is_const() || found.is_some() {
                return None;
            }
            match declarator.init.as_ref()?.get_inner_expression() {
                Expression::ObjectExpression(object) => found = Some(&**object),
                _ => return None,
            }
        }
    }
    found
}

/// `testMatch` of a config object literal (Jest's defaults without one).
fn object_patterns(object: &ObjectExpression<'_>) -> Option<Vec<String>> {
    let mut patterns = None;
    for property in &object.properties {
        let ObjectPropertyKind::ObjectProperty(property) = property else {
            return None;
        };
        if property.computed {
            return None;
        }
        let key = property.key.static_name()?;
        if REFUSED_KEYS.contains(&key.as_ref()) {
            return None;
        }
        if key != "testMatch" {
            continue;
        }
        if property.kind != PropertyKind::Init || property.shorthand || patterns.is_some() {
            return None;
        }
        patterns = Some(literal_patterns(&property.value)?);
    }
    Some(patterns.unwrap_or_else(default_patterns))
}

/// The strings of a literal pattern array (or a single literal).
pub(super) fn literal_patterns(value: &Expression<'_>) -> Option<Vec<String>> {
    match value.get_inner_expression() {
        Expression::StringLiteral(literal) => Some(vec![literal.value.to_string()]),
        Expression::ArrayExpression(array) => array
            .elements
            .iter()
            .map(|element| match element {
                ArrayExpressionElement::StringLiteral(literal) => Some(literal.value.to_string()),
                ArrayExpressionElement::TemplateLiteral(template) => {
                    template.single_quasi().map(|quasi| quasi.to_string())
                }
                _ => None,
            })
            .collect(),
        _ => None,
    }
}

/// Finds a member access to a test-selection key anywhere (`config.testMatch
/// = ..`, `config['testRegex']`): the exported object may not be what Jest
/// reads. It also records every identifier reference, so an exported binding
/// used anywhere but its export is refused (Devin on #18252).
struct MemberWrites {
    keys: &'static [&'static str],
    found: bool,
    /// Every identifier reference, by name.
    references: Vec<String>,
}

impl<'a> oxc_ast_visit::Visit<'a> for MemberWrites {
    fn visit_identifier_reference(&mut self, identifier: &oxc_ast::ast::IdentifierReference<'a>) {
        self.references.push(identifier.name.to_string());
    }

    fn visit_static_member_expression(
        &mut self,
        member: &oxc_ast::ast::StaticMemberExpression<'a>,
    ) {
        if self.keys.contains(&member.property.name.as_str()) {
            self.found = true;
        }
        oxc_ast_visit::walk::walk_static_member_expression(self, member);
    }

    fn visit_computed_member_expression(
        &mut self,
        member: &oxc_ast::ast::ComputedMemberExpression<'a>,
    ) {
        match member.expression.get_inner_expression() {
            Expression::StringLiteral(literal) if !self.keys.contains(&literal.value.as_str()) => {}
            Expression::NumericLiteral(_) => {}
            _ => self.found = true,
        }
        oxc_ast_visit::walk::walk_computed_member_expression(self, member);
    }
}

/// Spellings of the absolute workspace root: as given (made absolute) and
/// canonical. Jest matches `**/` patterns against an absolute path, so a
/// literal segment can match a directory above the workspace.
pub(super) fn absolute_root_spellings(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(path) = std::path::absolute(root) {
        out.push(normalized_path(&path));
    }
    if let Ok(path) = root.canonicalize() {
        out.push(canonical_spelling(&path, cfg!(windows)));
    }
    out.sort();
    out.dedup();
    out
}

/// A canonical path as Jest spells it: Windows' `canonicalize` puts a `\\?\`
/// in front of the drive letter, which is no part of the path Jest matches.
pub(super) fn canonical_spelling(path: &Path, windows: bool) -> String {
    normalized_path(&crate::analysis::plain_drive_verbatim_path(path, windows))
}

/// Whether Jest may run `file` (normalized, workspace-relative) for one
/// pattern of the config in `config_dir`. `true` whenever unsure.
pub(super) fn pattern_may_match(
    pattern: &str,
    config_dir: &str,
    file: &str,
    absolute_roots: &[String],
) -> bool {
    if pattern.starts_with('!') {
        // A negated pattern only removes files.
        return false;
    }
    let Some(globs) = widen(pattern) else {
        return true;
    };
    globs
        .iter()
        .any(|glob| glob_may_match(glob, config_dir, file, absolute_roots))
}

fn glob_may_match(glob: &str, config_dir: &str, file: &str, absolute_roots: &[String]) -> bool {
    if let Some(rest) = glob.strip_prefix("<rootDir>/") {
        let relative = if config_dir.is_empty() {
            Some(file)
        } else {
            file.strip_prefix(config_dir)
                .and_then(|rest| rest.strip_prefix('/'))
        };
        return relative.is_none_or(|relative| path_glob_matches(rest, relative));
    }
    if glob.starts_with("**/") {
        // `**` may absorb any prefix, so the relative path is one more
        // spelling; with no absolute spelling, relative-only is unsure.
        return absolute_roots.is_empty()
            || path_glob_matches(glob, file)
            || absolute_roots
                .iter()
                .any(|root| path_glob_matches(glob, &format!("{root}/{file}")));
    }
    true
}

/// Expansions cap for one pattern; past it the pattern counts as matching
/// every file.
const MAX_EXPANSIONS: usize = 64;

/// Plain `**` / `*` / `?` globs whose union matches at least what Jest's
/// pattern matches: `{a,b}` and `@(a|b)` expand to each alternative,
/// `?(a|b)` also to nothing, `+(a|b)` to each alternative followed by `*`,
/// `*(..)` and `!(..)` to `*`, and a `[..]` class to `?`. `None` for an
/// escape, a `<` other than a leading `<rootDir>/`, an unbalanced group, a
/// group that spans `/`, or more than [`MAX_EXPANSIONS`] globs.
fn widen(pattern: &str) -> Option<Vec<String>> {
    let (prefix, body) = match pattern.strip_prefix("<rootDir>/") {
        Some(rest) => ("<rootDir>/", rest),
        None => ("", pattern),
    };
    if body.contains(['\\', '<']) {
        return None;
    }
    let mut out = Vec::new();
    expand_into(body, &mut out)?;
    Some(
        out.into_iter()
            .map(|expanded| format!("{prefix}{expanded}"))
            .collect(),
    )
}

fn expand_into(pattern: &str, out: &mut Vec<String>) -> Option<()> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut index = 0;
    while let Some(&c) = chars.get(index) {
        let extglob =
            matches!(c, '?' | '@' | '+' | '*' | '!') && chars.get(index + 1) == Some(&'(');
        if !extglob && !matches!(c, '{' | '[' | '(' | '}' | ']' | ')') {
            index += 1;
            continue;
        }
        if matches!(c, '}' | ']' | ')') {
            return None;
        }
        let open_at = if extglob { index + 1 } else { index };
        let open = chars[open_at];
        let close = match open {
            '{' => '}',
            '[' => ']',
            _ => ')',
        };
        let separator = if open == '{' { ',' } else { '|' };
        let mut depth = 0usize;
        let mut end = None;
        let mut alternatives = vec![String::new()];
        for (offset, &inner) in chars.iter().enumerate().skip(open_at) {
            if inner == '/' {
                return None;
            }
            if matches!(inner, '{' | '[' | '(') {
                depth += 1;
                if depth == 1 {
                    continue;
                }
            } else if matches!(inner, '}' | ']' | ')') {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    if inner != close {
                        return None;
                    }
                    end = Some(offset);
                    break;
                }
            } else if depth == 1 && inner == separator && open != '[' {
                alternatives.push(String::new());
                continue;
            }
            alternatives.last_mut()?.push(inner);
        }
        let end = end?;
        let head: String = chars[..index].iter().collect();
        let tail: String = chars[end + 1..].iter().collect();
        // micromatch expands a range (`{1..3}`) and keeps a one-alternative
        // group (`{a}`) literal, braces included; neither is the plain list
        // of alternatives read here, so refuse the pattern (Graphite on
        // #18252): a too-narrow widening would read a real test as excluded.
        if open == '{'
            && !extglob
            && (alternatives.len() < 2 || alternatives.iter().any(|alt| alt.contains("..")))
        {
            return None;
        }
        let replacements: Vec<String> = match (open, extglob.then_some(c)) {
            ('[', _) => vec!["?".to_string()],
            (_, Some('*' | '!')) => vec!["*".to_string()],
            (_, Some('+')) => alternatives.iter().map(|alt| format!("{alt}*")).collect(),
            (_, Some('?')) => std::iter::once(String::new())
                .chain(alternatives.iter().cloned())
                .collect(),
            ('(', None) => return None,
            _ => alternatives,
        };
        for replacement in replacements {
            expand_into(&format!("{head}{replacement}{tail}"), out)?;
        }
        return Some(());
    }
    if out.len() >= MAX_EXPANSIONS {
        return None;
    }
    out.push(pattern.to_string());
    Some(())
}

#[cfg(test)]
pub(super) fn widen_for_test(pattern: &str) -> Option<Vec<String>> {
    widen(pattern)
}

#[cfg(test)]
pub(super) fn pattern_may_match_for_test(
    pattern: &str,
    config_dir: &str,
    file: &str,
    absolute_roots: &[String],
) -> bool {
    pattern_may_match(pattern, config_dir, file, absolute_roots)
}
