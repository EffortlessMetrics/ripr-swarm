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
use super::parse::{is_worker_failure, parse_on_worker};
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
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Relative-load hops followed from a test file.
const MAX_LOAD_HOPS: usize = 4;
/// Files visited per test file: what it loads, directly or not.
const MAX_LOADED_FILES: usize = 256;

/// Fewest files worth one more reading thread.
const MIN_FILES_PER_WORKER: usize = 8;

/// What one module loads and which imported prototypes it writes.
#[derive(Clone, Default)]
struct ModuleFacts {
    /// Relative specifiers the module loads, as written.
    loads: Vec<String>,
    /// Member names written on the prototype of an imported binding.
    prototype_writes: BTreeSet<String>,
}

/// One module's facts with its loads resolved to the files they name.
#[derive(Default)]
struct ResolvedFacts {
    /// Positions in [`Snapshot::files`], in load order. A load that names no
    /// file of the snapshot is left out.
    loads: Vec<usize>,
    prototype_writes: BTreeSet<String>,
}

/// The files this analysis read, and the facts of those asked about so far.
/// Each file is read and its loads resolved at most once per analysis.
struct Snapshot<'a> {
    /// Normalized path and source.
    files: Vec<(&'a str, &'a str)>,
    positions: HashMap<&'a str, usize>,
    facts: Vec<Option<ResolvedFacts>>,
}

/// The load search of one test file. All searches advance one hop at a time,
/// so the files a hop needs are known together and can be read in parallel.
struct LoadSearch {
    /// The file's tests, as a range of the test list.
    tests: std::ops::Range<usize>,
    seen: HashSet<usize>,
    frontier: Vec<usize>,
    written: BTreeSet<String>,
}

/// Add the prototype members a loaded module replaces to each test's
/// `member_replacements_in_file`.
pub(crate) fn apply_loaded_module_prototype_writes(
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
    let mut snapshot = Snapshot::new(&by_normalized);
    let candidates: Vec<usize> = (0..snapshot.files.len())
        .filter(|&file| may_write_prototype(snapshot.files[file].1))
        .collect();
    let workers = super::fact_prefetch::workers();
    snapshot.read(&candidates, workers);
    if !candidates
        .iter()
        .any(|&file| !snapshot.prototype_writes(file).is_empty())
    {
        return;
    }
    // Tests of one file are contiguous and share one list.
    let mut searches = Vec::new();
    let mut start = 0;
    while start < tests.len() {
        let file = &tests[start].file;
        let end = tests[start..]
            .iter()
            .position(|test| test.file != *file)
            .map_or(tests.len(), |offset| start + offset);
        // A test file outside the snapshot has no source, so it loads nothing.
        if let Some(position) = snapshot.position(&normalized_path(file)) {
            searches.push(LoadSearch::new(start..end, position));
        }
        start = end;
    }
    find_loaded_prototype_writes(&mut snapshot, &mut searches, workers);
    for search in searches {
        let mut merged: Vec<String> = tests[search.tests.start]
            .member_replacements_in_file
            .to_vec();
        let before = merged.len();
        for name in search.written {
            if !merged.contains(&name) {
                merged.push(name);
            }
        }
        if merged.len() != before {
            let shared: Shared<String> = merged.into();
            for test in &mut tests[search.tests] {
                test.member_replacements_in_file = shared.clone();
            }
        }
    }
}

/// Whether `source` can hold a prototype write on an imported binding.
fn may_write_prototype(source: &str) -> bool {
    source.contains("prototype") && may_load(source)
}

fn may_load(source: &str) -> bool {
    source.contains("import") || source.contains("require") || source.contains("from")
}

impl LoadSearch {
    fn new(tests: std::ops::Range<usize>, test_file: usize) -> Self {
        Self {
            tests,
            seen: HashSet::from([test_file]),
            frontier: vec![test_file],
            written: BTreeSet::new(),
        }
    }

    /// Read one hop: collect the frontier's writes, then move to the files it
    /// loads. The test file's own writes are already in its extraction facts
    /// and are not repeated.
    fn advance(&mut self, snapshot: &Snapshot<'_>, hop: usize) {
        let mut next = Vec::new();
        for file in std::mem::take(&mut self.frontier) {
            if hop > 0 {
                self.written
                    .extend(snapshot.prototype_writes(file).iter().cloned());
            }
            if hop == MAX_LOAD_HOPS {
                continue;
            }
            for &loaded in snapshot.loads(file) {
                if self.seen.len() >= MAX_LOADED_FILES {
                    break;
                }
                if self.seen.insert(loaded) {
                    next.push(loaded);
                }
            }
        }
        self.frontier = next;
    }
}

/// Fill each search's `written` with the prototype member names written by
/// the modules its test file loads, within the hop and file bounds.
fn find_loaded_prototype_writes(
    snapshot: &mut Snapshot<'_>,
    searches: &mut [LoadSearch],
    workers: usize,
) {
    for hop in 0..=MAX_LOAD_HOPS {
        let needed: BTreeSet<usize> = searches
            .iter()
            .flat_map(|search| search.frontier.iter().copied())
            .filter(|&file| snapshot.facts[file].is_none())
            // Only writes count on the last hop. Files that spell `prototype`
            // are read already; another needs a `\u` escape to name it.
            .filter(|&file| hop < MAX_LOAD_HOPS || snapshot.files[file].1.contains("\\u"))
            .collect();
        snapshot.read(&needed.into_iter().collect::<Vec<_>>(), workers);
        for search in &mut *searches {
            search.advance(snapshot, hop);
        }
    }
}

impl<'a> Snapshot<'a> {
    fn new(by_normalized: &'a HashMap<String, &'a String>) -> Self {
        let files: Vec<(&str, &str)> = by_normalized
            .iter()
            .map(|(path, source)| (path.as_str(), source.as_str()))
            .collect();
        Self {
            positions: files
                .iter()
                .enumerate()
                .map(|(position, (path, _))| (*path, position))
                .collect(),
            facts: files.iter().map(|_| None).collect(),
            files,
        }
    }

    fn position(&self, path: &str) -> Option<usize> {
        self.positions.get(path).copied()
    }

    /// The files `file` loads. Empty for a file that was not read.
    fn loads(&self, file: usize) -> &[usize] {
        self.facts[file].as_ref().map_or(&[], |facts| &facts.loads)
    }

    /// The writes of `file`. Empty for a file that was not read.
    fn prototype_writes(&self, file: usize) -> &BTreeSet<String> {
        static NONE: BTreeSet<String> = BTreeSet::new();
        self.facts[file]
            .as_ref()
            .map_or(&NONE, |facts| &facts.prototype_writes)
    }

    /// Read the facts of `wanted`, distinct files that were not read before,
    /// on up to `workers` threads. The facts are a pure function of the
    /// snapshot, so the schedule cannot change them.
    fn read(&mut self, wanted: &[usize], workers: usize) {
        let workers = workers.min(wanted.len() / MIN_FILES_PER_WORKER);
        if workers > 1 {
            for (file, facts) in self.read_in_parallel(wanted, workers) {
                self.facts[file] = Some(facts);
            }
        }
        for &file in wanted {
            if self.facts[file].is_none() {
                let (path, source) = self.files[file];
                let facts = module_facts(path, source).unwrap_or_default();
                self.facts[file] = Some(self.resolve(path, facts));
            }
        }
    }

    /// Facts of as many of `wanted` as the threads could read. A file whose
    /// parse worker failed is left out, so the caller reads it as it would
    /// without threads.
    fn read_in_parallel(&self, wanted: &[usize], workers: usize) -> Vec<(usize, ResolvedFacts)> {
        let next = AtomicUsize::new(0);
        let read_share = || {
            let mut found = Vec::new();
            while let Some(&file) = wanted.get(next.fetch_add(1, Ordering::Relaxed)) {
                let (path, source) = self.files[file];
                match module_facts(path, source) {
                    Err(reason) if is_worker_failure(&reason) => {}
                    facts => found.push((file, self.resolve(path, facts.unwrap_or_default()))),
                }
            }
            found
        };
        std::thread::scope(|scope| {
            let spawned: Vec<_> = (0..workers)
                .filter_map(|_| {
                    std::thread::Builder::new()
                        .name("ripr-ts-loads".to_string())
                        .spawn_scoped(scope, read_share)
                        .ok()
                })
                .collect();
            // A lost thread loses only its share, which the caller then reads.
            spawned
                .into_iter()
                .filter_map(|worker| worker.join().ok())
                .flatten()
                .collect()
        })
    }

    fn resolve(&self, path: &str, facts: ModuleFacts) -> ResolvedFacts {
        let dir = parent_dir(path);
        ResolvedFacts {
            loads: facts
                .loads
                .iter()
                .filter_map(|specifier| join_normalized(dir, specifier))
                .filter_map(|loaded| self.resolve_module(&loaded))
                .collect(),
            prototype_writes: facts.prototype_writes,
        }
    }

    /// The source of this analysis that a module path names. A file that is
    /// only on disk (untracked, or refused by the read budget) names nothing.
    fn resolve_module(&self, path: &str) -> Option<usize> {
        module_file_candidates(path)
            .into_iter()
            .find_map(|candidate| self.position(&candidate))
    }
}

/// Loads and imported-prototype writes of one module. Empty when it has
/// syntax errors; `Err` when the parse was refused or its worker failed.
fn module_facts(file: &str, source: &str) -> Result<ModuleFacts, String> {
    if !may_load(source) {
        return Ok(ModuleFacts::default());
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
