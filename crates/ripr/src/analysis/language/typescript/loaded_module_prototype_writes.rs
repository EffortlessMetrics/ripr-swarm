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
//!   starts at a name the file imports and ends in `.prototype`: a plain or
//!   compound assignment to a dotted or string-literal member, the literal
//!   keys of `Object.assign(X.prototype, { ... })`, and the literal key of
//!   `Object.defineProperty(X.prototype, 'key', ...)`. A file that patches a
//!   constructor it declares itself is the owner-side rule's subject and is
//!   not counted here;
//! - loads: relative static imports, re-exports, `require('...')` and
//!   `import('...')` with a literal specifier at any depth, followed
//!   [`MAX_LOAD_HOPS`] hops and [`MAX_LOADED_FILES`] files from the test
//!   file. A bare, aliased or computed specifier is not followed.
//!
//! The entry is a member name, as for an in-file replacement, so it can only
//! withhold a relation, never grant one. A patch that still calls the
//! original (`wrap(X.prototype.total)`) withholds too: the changed body may
//! run, but what the test observes is the wrapper's result.

use super::owners::extract_imports_for_test_file;
use super::parse::parse_on_worker;
use super::paths::{is_relative_specifier, normalized_path};
use super::setup_file_mocks::{join_normalized, parent_dir, resolve_module_file};
use super::source_type_for;
use super::types::{Shared, TypeScriptTest};
use oxc_ast::ast::{
    Argument, AssignmentExpression, AssignmentTarget, CallExpression, ExportAllDeclaration,
    ExportNamedDeclaration, Expression, ImportDeclaration, ImportExpression, ObjectPropertyKind,
    PropertyKey,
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
    root: &Path,
    sources: &HashMap<PathBuf, String>,
    tests: &mut [TypeScriptTest],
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
    let mut writers = false;
    for (file, source) in &by_normalized {
        if may_write_prototype(source) {
            let found = module_facts(file, source);
            writers |= !found.prototype_writes.is_empty();
            facts.insert(file.clone(), found);
        }
    }
    if !writers {
        return;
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
        let written = loaded_prototype_writes(root, &by_normalized, &mut facts, &test_file);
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
    root: &Path,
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
            let found = facts_for(root, sources, facts, &file);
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
                    .and_then(|path| resolve_module_file(root, sources, &path))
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

/// The facts of `file`, read once per analysis.
fn facts_for(
    root: &Path,
    sources: &HashMap<String, &String>,
    facts: &mut HashMap<String, ModuleFacts>,
    file: &str,
) -> ModuleFacts {
    if let Some(found) = facts.get(file) {
        return found.clone();
    }
    let owned;
    let source: Option<&str> = match sources.get(file) {
        Some(source) => Some(source),
        None => {
            owned = super::bounded_read::read_config_capped(&root.join(file)).ok();
            owned.as_deref()
        }
    };
    let found = source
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
    parse_on_worker(Path::new(file), source, |file, source, allocator| {
        let ret = Parser::new(allocator, source, source_type_for(file)).parse();
        if !ret.errors.is_empty() {
            return ModuleFacts::default();
        }
        let imports = extract_imports_for_test_file(&ret.program.body);
        let mut reader = Reader {
            imported: imports.iter().map(|import| import.local.as_str()).collect(),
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

struct Reader<'i> {
    /// Local names the module binds from an import or a `require`.
    imported: BTreeSet<&'i str>,
    facts: ModuleFacts,
}

impl Reader<'_> {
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

impl<'a> Visit<'a> for Reader<'_> {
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

impl Reader<'_> {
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

#[cfg(test)]
mod tests;
