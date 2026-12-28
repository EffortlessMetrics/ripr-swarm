//! Members a module the test loads replaces on a class it imports
//! (#18873, #22263, RIPR-SPEC-0243 rule 29).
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
//! A static member is written on the class itself (`Cart.total = ...`), and an
//! imported object of any kind can be written that way (`state.total = 0`).
//! Such an entry therefore keeps the exported name it was written on
//! (`Cart.total`, see [`static_member_replaced`]) and answers only for a
//! static method of that class.
//!
//! Bounded and syntax-only:
//!
//! - writers: a workspace source whose text holds `prototype` and a load
//!   (`import` / `require`). Counted, at any depth, on a receiver chain that
//!   starts at a name the file imports (an import, or a `require` binding
//!   declared at any depth) and ends in `.prototype`: a plain or
//!   compound assignment to a dotted or string-literal member, the literal
//!   keys of `Object.assign(X.prototype, { ... })`, and the literal key of
//!   `Object.defineProperty(X.prototype, 'key', ...)`, `Reflect.set` or
//!   `Reflect.defineProperty`, and the literal member a spy or stub call
//!   names (`vi.spyOn(X.prototype, 'key')`). The same forms on `X` itself
//!   count for a static method, when the source names one the diff changes.
//!   A file that patches a constructor it declares itself is the owner-side
//!   rule's subject and is not counted here;
//! - loads: relative static imports, re-exports, `require('...')` and
//!   `import('...')` with a literal specifier at any depth, followed
//!   [`MAX_LOAD_HOPS`] hops and [`MAX_LOADED_FILES`] files from the test
//!   file and from each runner setup file whose config governs it. A bare, aliased or computed specifier is not followed;
//! - files: only sources this analysis read (its snapshot of the workspace).
//!   A load that names no such source is not followed and nothing is read
//!   from disk, so an untracked file or one the read budget refused cannot
//!   change a committed-history result.
//!
//! The entry is a member name, as for an in-file replacement, so it can only
//! withhold a relation, never grant one. A patch that still calls the
//! original (`wrap(X.prototype.total)`) withholds too: the changed body may
//! run, but what the test observes is the wrapper's result.

use super::method_replacement_guard::REPLACEMENT_CALLS;
use super::owners::extract_imports_for_test_file;
use super::parse::parse_on_worker;
use super::paths::{is_relative_specifier, normalized_path};
use super::setup_file_mocks::{
    dir_contains, join_normalized, module_file_candidates, parent_dir, runner_setup_files,
};
use super::source_type_for;
use super::types::{Shared, TypeScriptImport, TypeScriptOwner, TypeScriptTest};
use crate::domain::OwnerKind;
use oxc_ast::ast::{
    Argument, AssignmentExpression, AssignmentTarget, BindingPattern, CallExpression,
    ExportAllDeclaration, ExportNamedDeclaration, Expression, ImportDeclaration, ImportExpression,
    ObjectPropertyKind, PropertyKey, VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// Relative-load hops followed from a test file.
const MAX_LOAD_HOPS: usize = 4;
/// Files visited per test file: what it loads, directly or not.
const MAX_LOADED_FILES: usize = 256;

/// Marks the holder of a static write whose exported name the writing module
/// does not show (a default import, a whole-module `require`). The local name
/// follows the mark: `*Cart`.
const UNNAMED_HOLDER: char = '*';

/// What one module loads and which imported classes it writes.
#[derive(Clone, Default)]
struct ModuleFacts {
    /// Relative specifiers the module loads, as written.
    loads: Vec<String>,
    /// Member names written on the prototype of an imported binding.
    prototype_writes: BTreeSet<String>,
    /// Members written on an imported binding itself: the exported name it
    /// holds (see [`UNNAMED_HOLDER`]) and the member.
    static_writes: BTreeSet<(String, String)>,
}

/// The static methods the diff can change, by member name.
fn changed_static_methods(
    owners: &[TypeScriptOwner],
    changed_paths: &[String],
) -> BTreeSet<String> {
    owners
        .iter()
        .filter(|owner| {
            owner.owner_kind == OwnerKind::ClassMethod
                && changed_paths.contains(&normalized_path(&owner.file))
        })
        .map(|owner| owner.name.clone())
        .collect()
}

/// Whether the test file, or a module it loads, replaces the static method
/// `owner` on its class. An entry `Holder.member` names the class by its
/// exported name, or by a local name of the test file that is imported as it.
/// A default or whole-module binding holds the class when the class is that
/// export, or when it carries the class's own name.
pub(crate) fn static_member_replaced(test: &TypeScriptTest, owner: &TypeScriptOwner) -> bool {
    let class = owner.class_name.as_deref();
    let holds = |holder: &str| match holder.strip_prefix(UNNAMED_HOLDER) {
        Some(local) => owner.class_default_export || Some(local) == class,
        None => {
            Some(holder) == class
                || test.imports_in_file.iter().any(|import| {
                    import.local == holder
                        && match exported_name(import) {
                            Some(exported) => Some(exported.as_str()) == class,
                            None => owner.class_default_export,
                        }
                })
        }
    };
    owner.owner_kind == OwnerKind::ClassMethod
        && test.member_replacements_in_file.iter().any(|entry| {
            entry
                .split_once('.')
                .is_some_and(|(holder, member)| member == owner.name && holds(holder))
        })
}

/// Add the members a loaded module replaces to each test's
/// `member_replacements_in_file`.
pub(crate) fn apply_loaded_module_prototype_writes(
    root: &Path,
    workspace_files: &[PathBuf],
    sources: &HashMap<PathBuf, String>,
    owners: &[TypeScriptOwner],
    changed_paths: &[String],
    tests: &mut [TypeScriptTest],
) {
    if tests.is_empty() {
        return;
    }
    let statics = changed_static_methods(owners, changed_paths);
    let may_write = |source: &str| {
        may_write_prototype(source)
            || (may_load(source) && statics.iter().any(|name| source.contains(name.as_str())))
    };
    // Cheap text gate: without a possible writer there is nothing to add and
    // no file is parsed.
    if !sources.values().any(|source| may_write(source)) {
        return;
    }
    let by_normalized: HashMap<String, &String> = sources
        .iter()
        .map(|(path, source)| (normalized_path(path), source))
        .collect();
    let mut facts: HashMap<String, ModuleFacts> = HashMap::new();
    let mut writers = false;
    for (file, source) in &by_normalized {
        if may_write(source) {
            let found = module_facts(file, source);
            writers |= !found.prototype_writes.is_empty()
                || found
                    .static_writes
                    .iter()
                    .any(|(_, member)| statics.contains(member));
            facts.insert(file.clone(), found);
        }
    }
    if !writers {
        return;
    }
    let setup_files = runner_setup_files(root, workspace_files, sources, tests);
    // Tests of one file are contiguous and share one list.
    let mut start = 0;
    while start < tests.len() {
        let file = tests[start].file.clone();
        let end = tests[start..]
            .iter()
            .position(|test| test.file != file)
            .map_or(tests.len(), |offset| start + offset);
        let test_file = normalized_path(&file);
        let setup: Vec<String> = setup_files
            .iter()
            .filter(|(config_dir, _)| dir_contains(config_dir, &test_file))
            .flat_map(|(_, files)| files.iter().cloned())
            .collect();
        let written = loaded_writes(&by_normalized, &mut facts, &test_file, setup, &statics);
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

/// The replacement entries of the modules `test_file` and its `setup` files
/// load, within the hop and file bounds: a prototype member by name, a
/// changed static method as `Holder.member`. The test file's own writes are
/// already in its extraction facts and are not repeated.
fn loaded_writes(
    sources: &HashMap<String, &String>,
    facts: &mut HashMap<String, ModuleFacts>,
    test_file: &str,
    setup: Vec<String>,
    statics: &BTreeSet<String>,
) -> BTreeSet<String> {
    let mut written = BTreeSet::new();
    let mut seen: BTreeSet<String> = BTreeSet::from([test_file.to_string()]);
    let mut frontier = vec![test_file.to_string()];
    // The runner loads a setup file before the test file: one hop away.
    let mut next: Vec<String> = setup
        .into_iter()
        .filter(|file| seen.insert(file.clone()))
        .collect();
    for hop in 0..=MAX_LOAD_HOPS {
        for file in frontier {
            let found = facts_for(sources, facts, &file);
            if hop > 0 {
                written.extend(found.prototype_writes.iter().cloned());
                written.extend(
                    found
                        .static_writes
                        .iter()
                        .filter(|(_, member)| statics.contains(member))
                        .map(|(holder, member)| format!("{holder}.{member}")),
                );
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
        frontier = std::mem::take(&mut next);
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

/// Loads and imported-class writes of one module. Empty when it cannot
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
        // Bindings are collected before any write is read, so a write that
        // comes before its `require` declaration in source order (a hoisted
        // function, a helper declared above the loader) still counts.
        let mut bindings = RequireBindings {
            names: imports
                .iter()
                .map(|import| (import.local.clone(), exported_name(import)))
                .collect(),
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

/// The exported name `import` binds, when the statement shows one.
fn exported_name(import: &TypeScriptImport) -> Option<String> {
    import
        .imported
        .clone()
        .filter(|name| !import.namespace && name != "default")
}

/// First pass: every local name bound from `require('<literal>')` or
/// `await import('<literal>')`, at any depth, on top of the top-level import
/// records, with the exported name it holds when the binding shows one.
struct RequireBindings {
    names: BTreeMap<String, Option<String>>,
}

impl<'a> Visit<'a> for RequireBindings {
    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        // `const { Cart } = require('./cart')` or `const Cart =
        // require('./cart').Cart` inside a function: the top-level import
        // records do not hold it.
        if let Some(init) = declarator.init.as_ref()
            && reads_literal_require(init)
        {
            for identifier in declarator.id.get_binding_identifiers() {
                self.names.insert(identifier.name.to_string(), None);
            }
            match &declarator.id {
                // `const D = require('./cart').Cart`
                BindingPattern::BindingIdentifier(local) => {
                    if let Expression::StaticMemberExpression(member) = init.get_inner_expression()
                        && member.property.name != "default"
                    {
                        self.names.insert(
                            local.name.to_string(),
                            Some(member.property.name.to_string()),
                        );
                    }
                }
                // `const { Cart: D } = require('./cart')`
                BindingPattern::ObjectPattern(pattern) => {
                    for property in &pattern.properties {
                        if let Some(key) = property.key.static_name()
                            && key != "default"
                            && let BindingPattern::BindingIdentifier(local) = &property.value
                        {
                            self.names
                                .insert(local.name.to_string(), Some(key.to_string()));
                        }
                    }
                }
                _ => {}
            }
        }
        walk::walk_variable_declarator(self, declarator);
    }
}

struct Reader {
    /// Local names the module binds from an import or a `require`, at any
    /// depth. A name bound inside one function counts in the whole file:
    /// scopes are not tracked, and a wider reading can only withhold. The
    /// value is the exported name it holds, when shown.
    imported: BTreeMap<String, Option<String>>,
    facts: ModuleFacts,
}

impl Reader {
    fn load(&mut self, specifier: &str) {
        if is_relative_specifier(specifier) && !self.facts.loads.iter().any(|s| s == specifier) {
            self.facts.loads.push(specifier.to_string());
        }
    }

    /// What a write to a member of `object` replaces, read through
    /// parentheses and TypeScript casts, when `object` is a chain
    /// `ROOT[.member]*` with an imported `ROOT`: the prototype when the chain
    /// ends in `.prototype`, else the exported object it names.
    fn imported_target(&self, object: &Expression<'_>) -> Option<Target> {
        let unnamed = |local: &str| Target::Object(format!("{UNNAMED_HOLDER}{local}"));
        let mut last: Option<String> = None;
        let mut current = object.get_inner_expression();
        loop {
            match current {
                Expression::Identifier(root) => {
                    let exported = self.imported.get(root.name.as_str())?;
                    return Some(match last {
                        Some(name) if name == "prototype" => Target::Prototype,
                        Some(name) if name != "default" => Target::Object(name),
                        None if exported.is_some() => {
                            Target::Object(exported.clone().unwrap_or_default())
                        }
                        _ => unnamed(root.name.as_str()),
                    });
                }
                Expression::StaticMemberExpression(member) => {
                    last.get_or_insert_with(|| member.property.name.to_string());
                    current = member.object.get_inner_expression();
                }
                // `(await import('./cart')).Cart.total = ...`
                loaded if reads_literal_require(loaded) => {
                    return Some(match last {
                        Some(name) if name == "prototype" => Target::Prototype,
                        Some(name) if name != "default" => Target::Object(name),
                        _ => unnamed(""),
                    });
                }
                _ => return None,
            }
        }
    }

    fn write(&mut self, target: &Target, name: &str) {
        match target {
            Target::Prototype => {
                self.facts.prototype_writes.insert(name.to_string());
            }
            Target::Object(holder) => {
                self.facts
                    .static_writes
                    .insert((holder.clone(), name.to_string()));
            }
        }
    }

    /// The literal members `call` writes on its first argument.
    fn called_writes(&mut self, call: &CallExpression<'_>) {
        let (callee, receiver) = match call.callee.get_inner_expression() {
            Expression::Identifier(callee) => (callee.name.as_str(), None),
            Expression::StaticMemberExpression(callee) => (
                callee.property.name.as_str(),
                match callee.object.get_inner_expression() {
                    Expression::Identifier(object) => Some(object.name.as_str()),
                    // `t.mock.method(..)`
                    Expression::StaticMemberExpression(object) => {
                        Some(object.property.name.as_str())
                    }
                    _ => None,
                },
            ),
            _ => return,
        };
        let Some(target) = call
            .arguments
            .first()
            .and_then(Argument::as_expression)
            .and_then(|target| self.imported_target(target))
        else {
            return;
        };
        match (receiver, callee) {
            (Some("Object"), "assign") => {
                for argument in call.arguments.iter().skip(1) {
                    self.object_literal_keys(&target, argument);
                }
            }
            (Some("Object"), "defineProperties") => {
                if let Some(argument) = call.arguments.get(1) {
                    self.object_literal_keys(&target, argument);
                }
            }
            (Some("Object" | "Reflect"), "defineProperty") | (Some("Reflect"), "set") => {
                self.literal_key(&target, call);
            }
            // `text.replace(pattern, 'total')` and other methods called
            // `method` replace no member.
            (receiver, "method") if receiver != Some("mock") => {}
            (_, "replace") if call.arguments.len() < 3 => {}
            (_, callee) if REPLACEMENT_CALLS.contains(&callee) => self.literal_key(&target, call),
            _ => {}
        }
    }

    /// The member a string literal in second place names.
    fn literal_key(&mut self, target: &Target, call: &CallExpression<'_>) {
        if let Some(Expression::StringLiteral(key)) = call
            .arguments
            .get(1)
            .and_then(Argument::as_expression)
            .map(Expression::get_inner_expression)
        {
            self.write(target, key.value.as_str());
        }
    }
}

/// What a member write changes.
enum Target {
    /// The prototype of an imported class.
    Prototype,
    /// The imported object itself, by exported name (see [`UNNAMED_HOLDER`]).
    Object(String),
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
            AssignmentTarget::StaticMemberExpression(member) => {
                if let Some(target) = self.imported_target(&member.object) {
                    self.write(&target, member.property.name.as_str());
                }
            }
            AssignmentTarget::ComputedMemberExpression(member) => {
                if let Expression::StringLiteral(key) = member.expression.get_inner_expression()
                    && let Some(target) = self.imported_target(&member.object)
                {
                    self.write(&target, key.value.as_str());
                }
            }
            _ => {}
        }
        walk::walk_assignment_expression(self, assign);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Expression::Identifier(callee) = call.callee.get_inner_expression()
            && callee.name == "require"
            && let [Argument::StringLiteral(specifier)] = call.arguments.as_slice()
        {
            self.load(specifier.value.as_str());
        }
        self.called_writes(call);
        walk::walk_call_expression(self, call);
    }
}

impl Reader {
    /// The static keys of an object-literal argument.
    fn object_literal_keys(&mut self, target: &Target, argument: &Argument<'_>) {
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
                    self.write(target, key.name.as_str());
                }
                PropertyKey::StringLiteral(key) => self.write(target, key.value.as_str()),
                _ => {}
            }
        }
    }
}

/// Whether `expression` is `require('<literal>')`, `await
/// import('<literal>')` or a member read off either.
fn reads_literal_require(expression: &Expression<'_>) -> bool {
    let mut current = expression.get_inner_expression();
    loop {
        match current {
            Expression::StaticMemberExpression(member) => {
                current = member.object.get_inner_expression();
            }
            Expression::AwaitExpression(awaited) => {
                return matches!(
                    awaited.argument.get_inner_expression(),
                    Expression::ImportExpression(import)
                        if matches!(
                            import.source.get_inner_expression(),
                            Expression::StringLiteral(_)
                        )
                );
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
