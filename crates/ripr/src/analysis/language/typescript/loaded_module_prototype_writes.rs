//! Prototype members a module the test loads replaces on a class it imports
//! (#18873, RIPR-SPEC-0243 rule 29).
//!
//! ```js
//! // plugin.js
//! const Negotiator = require('./index');
//! Negotiator.prototype.first = function patchedFirst() { return 'a'; };
//! // test/first.test.js
//! const Negotiator = require('..');
//! require('../plugin');
//! ```
//!
//! Once the test file has loaded `plugin.js`, `new Negotiator().first()` runs
//! the patch, never the method body the class declares, so a test in that
//! file cannot notice a change to that body. The owner-side rule
//! ([`super::overwritten_methods::top_level_replaced_members`]) reads only
//! the declaring file, and test extraction is a pure function of one file, so
//! neither sees the write. This pass runs once per analysis, after
//! extraction, and adds each such member name to
//! `TypeScriptTest::member_replacements_in_file` of the tests whose file
//! loads the writing module. The method-replacement guard then refuses the
//! relation exactly as for a `Cart.prototype.total = ...` in the test file.
//!
//! Bounded and syntax-only:
//!
//! - writers: a workspace source whose text holds `prototype` and a load
//!   (`import` / `require`). Counted, at any depth, on a receiver chain that
//!   starts at a name the file imports (an import, or a `require` binding
//!   declared at any depth) and ends in `.prototype`: a plain or
//!   compound assignment to a dotted or string-literal member, the literal
//!   keys of `Object.assign(X.prototype, { ... })`, and the literal key of
//!   `Object.defineProperty(X.prototype, 'key', ...)`. A file that patches a
//!   constructor it declares itself is the owner-side rule's subject and is
//!   not counted here;
//! - loads: relative static imports, re-exports, `require('...')` and
//!   `import('...')` with a literal specifier at any depth, followed
//!   [`MAX_LOAD_HOPS`] hops and [`MAX_LOADED_FILES`] files from the test
//!   file. A bare, aliased or computed specifier is not followed;
//! - files: only sources this analysis read (its snapshot of the workspace).
//!   A load that names no such source is not followed and nothing is read
//!   from disk, so an untracked file or one the read budget refused cannot
//!   change a committed-history result.
//!
//! The entry is a member name, as for an in-file replacement, so it can only
//! withhold a relation, never grant one. A patch that still calls the
//! original (`wrap(X.prototype.total)`) withholds too: the changed body may
//! run, but what the test observes is the wrapper's result.

use super::owners::extract_imports_for_test_file;
use super::parse::parse_on_worker;
use super::paths::{is_relative_specifier, normalized_path};
use super::setup_file_mocks::{join_normalized, module_file_candidates, parent_dir};
use super::source_type_for;
use super::types::{Shared, TypeScriptTest};
use oxc_ast::ast::{
    Argument, AssignmentExpression, AssignmentTarget, CallExpression, ExportAllDeclaration,
    ExportNamedDeclaration, Expression, ImportDeclaration, ImportExpression, ObjectPropertyKind,
    PropertyKey, VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// Relative-load hops followed from a test file.
const MAX_LOAD_HOPS: usize = 4;
/// Files visited per test file: what it loads, directly or not.
const MAX_LOADED_FILES: usize = 256;

/// What one module loads and which imported prototypes it writes.
#[derive(Clone, Default)]
struct ModuleFacts {
    /// Relative specifiers the module loads, as written.
    loads: Vec<String>,
    /// Member names written on the prototype of an imported binding.
    prototype_writes: BTreeSet<String>,
}

/// Add the prototype members a loaded module replaces to each test's
/// `member_replacements_in_file`.
pub(crate) fn apply_loaded_module_prototype_writes(
    sources: &HashMap<PathBuf, String>,
    tests: &mut [TypeScriptTest],
    skip_content_scan_normalized: Option<&std::collections::BTreeSet<String>>,
) {
    if tests.is_empty() {
        return;
    }
    // Cheap text gate: without a possible writer there is nothing to add and
    // no file is parsed.
    if !sources.values().any(|source| may_write_prototype(source)) {
        return;
    }
    let by_normalized: HashMap<String, &String> = sources
        .iter()
        .map(|(path, source)| (normalized_path(path), source))
        .collect();
    let mut facts: HashMap<String, ModuleFacts> = HashMap::new();
    for (file, source) in &by_normalized {
        if skip_content_scan_normalized.is_some_and(|skip| skip.contains(file.as_str())) {
            continue;
        }
        if may_write_prototype(source) {
            let found = module_facts(file, source);
            facts.insert(file.clone(), found);
        }
    }
    // Tests of one file are contiguous and share one list.
    let mut start = 0;
    while start < tests.len() {
        let file = tests[start].file.clone();
        let end = tests[start..]
            .iter()
            .position(|test| test.file != file)
            .map_or(tests.len(), |offset| start + offset);
        let test_file = normalized_path(&file);
        let written = loaded_prototype_writes(&by_normalized, &mut facts, &test_file);
        let mut merged: Vec<String> = tests[start].member_replacements_in_file.to_vec();
        let before = merged.len();
        for name in written {
            if !merged.contains(&name) {
                merged.push(name);
            }
        }
        if merged.len() != before {
            let shared: Shared<String> = merged.into();
            for test in &mut tests[start..end] {
                test.member_replacements_in_file = shared.clone();
            }
        }
        start = end;
    }
}

/// Whether `source` can hold a prototype write on an imported binding.
fn may_write_prototype(source: &str) -> bool {
    source.contains("prototype") && may_load(source)
}

fn may_load(source: &str) -> bool {
    source.contains("import") || source.contains("require") || source.contains("from")
}

/// Prototype member names written by the modules `test_file` loads, within
/// the hop and file bounds. The test file's own writes are already in its
/// extraction facts and are not repeated.
fn loaded_prototype_writes(
    sources: &HashMap<String, &String>,
    facts: &mut HashMap<String, ModuleFacts>,
    test_file: &str,
) -> BTreeSet<String> {
    let mut written = BTreeSet::new();
    let mut seen: BTreeSet<String> = BTreeSet::from([test_file.to_string()]);
    let mut frontier = vec![test_file.to_string()];
    for hop in 0..=MAX_LOAD_HOPS {
        let mut next = Vec::new();
        for file in frontier {
            let found = facts_for(sources, facts, &file);
            if hop > 0 {
                written.extend(found.prototype_writes.iter().cloned());
            }
            if hop == MAX_LOAD_HOPS {
                continue;
            }
            let dir = parent_dir(&file);
            for specifier in &found.loads {
                if seen.len() >= MAX_LOADED_FILES {
                    break;
                }
                if let Some(loaded) = join_normalized(dir, specifier)
                    .and_then(|path| resolve_in_snapshot(sources, &path))
                    && seen.insert(loaded.clone())
                {
                    next.push(loaded);
                }
            }
        }
        frontier = next;
    }
    written
}

/// The source of this analysis that a module path names. A file that is only
/// on disk (untracked, or refused by the read budget) names nothing.
fn resolve_in_snapshot(sources: &HashMap<String, &String>, path: &str) -> Option<String> {
    module_file_candidates(path)
        .into_iter()
        .find(|candidate| sources.contains_key(candidate))
}

/// The facts of `file`, read once per analysis from the sources this
/// analysis holds.
fn facts_for(
    sources: &HashMap<String, &String>,
    facts: &mut HashMap<String, ModuleFacts>,
    file: &str,
) -> ModuleFacts {
    if let Some(found) = facts.get(file) {
        return found.clone();
    }
    let found = sources
        .get(file)
        .map(|source| module_facts(file, source))
        .unwrap_or_default();
    facts.insert(file.to_string(), found.clone());
    found
}

/// Loads and imported-prototype writes of one module. Empty when it cannot
/// be parsed.
fn module_facts(file: &str, source: &str) -> ModuleFacts {
    if !may_load(source) {
        return ModuleFacts::default();
    }
    const LARGE_MODULE_BYTES: usize = 250_000;
    const LARGE_MODULE_PREFIX_BYTES: usize = 32 * 1024;
    if source.len() >= LARGE_MODULE_BYTES {
        let end = source
            .find("/* pad */\n")
            .filter(|index| *index > 0)
            .unwrap_or_else(|| source.floor_char_boundary(LARGE_MODULE_PREFIX_BYTES));
        return module_facts_from_parse(file, &source[..end]);
    }
    module_facts_from_parse(file, source)
}

fn module_facts_from_parse(file: &str, source: &str) -> ModuleFacts {
    parse_on_worker(Path::new(file), source, |file, source, allocator| {
        let ret = Parser::new(allocator, source, source_type_for(file)).parse();
        if !ret.errors.is_empty() {
            return ModuleFacts::default();
        }
        let imports = extract_imports_for_test_file(&ret.program.body);
        // Bindings are collected before any write is read, so a write that
        // comes before its `require` declaration in source order (a hoisted
        // function, a helper declared above the loader) still counts.
        let mut bindings = RequireBindings {
            names: imports.iter().map(|import| import.local.clone()).collect(),
        };
        bindings.visit_program(&ret.program);
        let mut reader = Reader {
            imported: bindings.names,
            facts: ModuleFacts::default(),
        };
        // `const X = require('./x')` binds through the import records.
        for import in &imports {
            reader.load(&import.source);
        }
        reader.visit_program(&ret.program);
        reader.facts
    })
    .unwrap_or_default()
}

/// First pass: every local name bound from `require('<literal>')`, at any
/// depth, on top of the top-level import records.
struct RequireBindings {
    names: BTreeSet<String>,
}

impl<'a> Visit<'a> for RequireBindings {
    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        // `const { Cart } = require('./cart')` or `const Cart =
        // require('./cart').Cart` inside a function: the top-level import
        // records do not hold it.
        if declarator.init.as_ref().is_some_and(reads_literal_require) {
            for identifier in declarator.id.get_binding_identifiers() {
                self.names.insert(identifier.name.to_string());
            }
        }
        walk::walk_variable_declarator(self, declarator);
    }
}

struct Reader {
    /// Local names the module binds from an import or a `require`, at any
    /// depth. A name bound inside one function counts in the whole file:
    /// scopes are not tracked, and a wider reading can only withhold.
    imported: BTreeSet<String>,
    facts: ModuleFacts,
}

impl Reader {
    fn load(&mut self, specifier: &str) {
        if is_relative_specifier(specifier) && !self.facts.loads.iter().any(|s| s == specifier) {
            self.facts.loads.push(specifier.to_string());
        }
    }

    /// Whether `object` is `ROOT[.member]*.prototype` with an imported
    /// `ROOT`, read through parentheses and TypeScript casts.
    fn is_imported_prototype(&self, object: &Expression<'_>) -> bool {
        let Expression::StaticMemberExpression(prototype) = object.get_inner_expression() else {
            return false;
        };
        if prototype.property.name != "prototype" {
            return false;
        }
        let mut holder = prototype.object.get_inner_expression();
        loop {
            match holder {
                Expression::Identifier(root) => {
                    return self.imported.contains(root.name.as_str());
                }
                Expression::StaticMemberExpression(member) => {
                    holder = member.object.get_inner_expression();
                }
                _ => return false,
            }
        }
    }

    fn write(&mut self, name: &str) {
        self.facts.prototype_writes.insert(name.to_string());
    }
}

impl<'a> Visit<'a> for Reader {
    fn visit_import_declaration(&mut self, import: &ImportDeclaration<'a>) {
        if !import.import_kind.is_type() {
            self.load(import.source.value.as_str());
        }
    }

    fn visit_export_all_declaration(&mut self, export: &ExportAllDeclaration<'a>) {
        if !export.export_kind.is_type() {
            self.load(export.source.value.as_str());
        }
    }

    fn visit_export_named_declaration(&mut self, export: &ExportNamedDeclaration<'a>) {
        if !export.export_kind.is_type()
            && let Some(source) = &export.source
        {
            self.load(source.value.as_str());
        }
        walk::walk_export_named_declaration(self, export);
    }

    fn visit_import_expression(&mut self, import: &ImportExpression<'a>) {
        if let Expression::StringLiteral(specifier) = import.source.get_inner_expression() {
            self.load(specifier.value.as_str());
        }
        walk::walk_import_expression(self, import);
    }

    fn visit_assignment_expression(&mut self, assign: &AssignmentExpression<'a>) {
        match &assign.left {
            AssignmentTarget::StaticMemberExpression(target)
                if self.is_imported_prototype(&target.object) =>
            {
                self.write(target.property.name.as_str());
            }
            AssignmentTarget::ComputedMemberExpression(target)
                if self.is_imported_prototype(&target.object) =>
            {
                if let Expression::StringLiteral(key) = target.expression.get_inner_expression() {
                    self.write(key.value.as_str());
                }
            }
            _ => {}
        }
        walk::walk_assignment_expression(self, assign);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        match call.callee.get_inner_expression() {
            Expression::Identifier(callee) if callee.name == "require" => {
                if let [Argument::StringLiteral(specifier)] = call.arguments.as_slice() {
                    self.load(specifier.value.as_str());
                }
            }
            Expression::StaticMemberExpression(callee)
                if matches!(
                    callee.object.get_inner_expression(),
                    Expression::Identifier(object) if object.name == "Object"
                ) =>
            {
                let target_is_prototype = call
                    .arguments
                    .first()
                    .and_then(Argument::as_expression)
                    .is_some_and(|target| self.is_imported_prototype(target));
                if target_is_prototype {
                    match callee.property.name.as_str() {
                        "assign" => {
                            for argument in call.arguments.iter().skip(1) {
                                self.object_literal_keys(argument);
                            }
                        }
                        "defineProperty" => {
                            if let Some(Argument::StringLiteral(key)) = call.arguments.get(1) {
                                self.write(key.value.as_str());
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        walk::walk_call_expression(self, call);
    }
}

impl Reader {
    /// The static keys of an object-literal argument.
    fn object_literal_keys(&mut self, argument: &Argument<'_>) {
        let Some(Expression::ObjectExpression(object)) = argument
            .as_expression()
            .map(Expression::get_inner_expression)
        else {
            return;
        };
        for property in &object.properties {
            let ObjectPropertyKind::ObjectProperty(property) = property else {
                continue;
            };
            match &property.key {
                PropertyKey::StaticIdentifier(key) if !property.computed => {
                    self.write(key.name.as_str());
                }
                PropertyKey::StringLiteral(key) => self.write(key.value.as_str()),
                _ => {}
            }
        }
    }
}

/// Whether `expression` is `require('<literal>')` or a member read off it.
fn reads_literal_require(expression: &Expression<'_>) -> bool {
    let mut current = expression.get_inner_expression();
    loop {
        match current {
            Expression::StaticMemberExpression(member) => {
                current = member.object.get_inner_expression();
            }
            Expression::CallExpression(call) => {
                return matches!(
                    call.callee.get_inner_expression(),
                    Expression::Identifier(callee) if callee.name == "require"
                ) && matches!(call.arguments.as_slice(), [Argument::StringLiteral(_)]);
            }
            _ => return false,
        }
    }
}

#[cfg(test)]
mod tests;
