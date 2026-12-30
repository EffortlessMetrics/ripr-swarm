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
use super::parse::{is_worker_failure, parse_on_worker};
use super::paths::{is_relative_specifier, normalized_path};
use super::related_tests::{import_source_matches_owner, is_javascript_identifier_char};
use super::setup_file_mocks::{
    dir_contains, join_normalized, module_file_candidates, parent_dir, runner_setup_files,
};
use super::source_type_for;
use super::tsconfig::TsAliasMap;
use super::types::{Shared, TypeScriptImport, TypeScriptOwner, TypeScriptTest};
use crate::domain::OwnerKind;
use oxc_ast::ast::{
    Argument, AssignmentExpression, AssignmentTarget, BindingPattern, CallExpression,
    ExportAllDeclaration, ExportNamedDeclaration, Expression, ImportDeclaration, ImportExpression,
    ObjectPropertyKind, PropertyKey, VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Relative-load hops followed from a test file.
const MAX_LOAD_HOPS: usize = 4;
/// Files visited per test file: what it loads, directly or not.
const MAX_LOADED_FILES: usize = 256;

/// Fewest files worth one more reading thread.
const MIN_FILES_PER_WORKER: usize = 8;

/// Marks the holder of a static write whose exported name the writing module
/// does not show (a default import, a whole-module `require`). The local name
/// follows the mark: `*Cart`.
const UNNAMED_HOLDER: char = '*';
/// In the entry of a write a loaded module makes, separates the member from
/// the owner file the written binding leads to: `Cart.total@src/cart.ts`. The
/// file is empty when the binding cannot be followed. An entry without it was
/// written in the test file.
const HOLDER_FILE: char = '@';

/// What one module loads and which imported classes it writes.
#[derive(Default)]
struct ModuleFacts {
    /// Relative specifiers the module loads, as written.
    loads: Vec<String>,
    /// Whether the module loads a specifier that is not followed, or could
    /// not be parsed: what it exports may come from any file.
    opaque: bool,
    /// Member names written on the prototype of an imported binding.
    prototype_writes: BTreeSet<String>,
    /// Members written on an imported binding itself.
    static_writes: BTreeSet<StaticWrite>,
}

/// One member written on an imported object.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct StaticWrite {
    /// The exported name the binding holds (see [`UNNAMED_HOLDER`]).
    holder: String,
    member: String,
    /// The specifier the binding was imported from, as written.
    source: String,
}

/// What an imported local name holds.
#[derive(Clone, PartialEq, Eq)]
struct Binding {
    /// The exported name, when the import shows one.
    exported: Option<String>,
    /// The specifier it comes from, as written.
    source: String,
}

/// One module's facts with its loads resolved to the files they name.
#[derive(Default)]
struct ResolvedFacts {
    /// Positions in [`Snapshot::files`], in load order; `None` for a load
    /// that names no file of the snapshot.
    loads: Vec<Option<usize>>,
    opaque: bool,
    prototype_writes: BTreeSet<String>,
    static_writes: BTreeSet<StaticWrite>,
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
    /// The setup files the runner loads before the test file: one hop away.
    setup: Vec<usize>,
    written: BTreeSet<String>,
}

/// The files a module leads to through its loads, as positions in
/// [`Snapshot::files`].
#[derive(Default)]
struct Reach {
    files: HashSet<usize>,
    /// A load on the way is not followed, so the list may be incomplete.
    open: bool,
}

/// The static methods the diff can change: the files that declare one, by
/// member name.
fn changed_static_methods(
    owners: &[TypeScriptOwner],
    changed_paths: &[String],
) -> BTreeMap<String, BTreeSet<String>> {
    let mut statics: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for owner in owners {
        let file = normalized_path(&owner.file);
        if owner.owner_kind == OwnerKind::ClassMethod && changed_paths.contains(&file) {
            statics.entry(owner.name.clone()).or_default().insert(file);
        }
    }
    statics
}

/// Whether the test file, or a module it loads, replaces the static method
/// `owner` on its class.
///
/// An entry of the test file names the class by its exported name, or by a
/// local name that is imported as it; a default or whole-module import counts
/// when it names the class's file and the class is that export. An entry of a loaded module names it by
/// its exported name, or by a default or whole-module binding when the class
/// is that export or has the binding's name; the binding must lead to the
/// class's file. One that cannot be followed is judged by the name alone.
pub(crate) fn static_member_replaced(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    let class = owner.class_name.as_deref();
    let in_test_file = |holder: &str| {
        Some(holder) == class
            || test.imports_in_file.iter().any(|import| {
                import.local == holder
                    && match exported_name(import).filter(|_| !import.namespace) {
                        Some(exported) => Some(exported.as_str()) == class,
                        None => {
                            owner.class_default_export
                                && import_source_matches_owner(
                                    import,
                                    &test.file,
                                    owner,
                                    alias_map,
                                    workspace_root,
                                )
                        }
                    }
            })
    };
    let in_loaded_module = |holder: &str, file: &str| {
        let followed = !file.is_empty();
        let named = match holder.strip_prefix(UNNAMED_HOLDER) {
            Some(local) => Some(local) == class || (followed && owner.class_default_export),
            None => Some(holder) == class,
        };
        named && (!followed || file == normalized_path(&owner.file))
    };
    owner.owner_kind == OwnerKind::ClassMethod
        && test.member_replacements_in_file.iter().any(|entry| {
            let Some((holder, member)) = entry.split_once('.') else {
                return false;
            };
            match member.split_once(HOLDER_FILE) {
                Some((member, file)) => member == owner.name && in_loaded_module(holder, file),
                None => member == owner.name && in_test_file(holder),
            }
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
            || (may_load(source) && statics.keys().any(|name| names_member(source, name)))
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
    let mut snapshot = Snapshot::new(&by_normalized);
    let candidates: Vec<usize> = (0..snapshot.files.len())
        .filter(|&file| may_write(snapshot.files[file].1))
        .collect();
    let workers = super::fact_prefetch::workers();
    snapshot.read(&candidates, workers);
    let writers = candidates
        .iter()
        .filter_map(|&file| snapshot.facts[file].as_ref())
        .any(|found| {
            !found.prototype_writes.is_empty()
                || found
                    .static_writes
                    .iter()
                    .any(|write| statics.contains_key(&write.member))
        });
    if !writers {
        return;
    }
    let setup_files = runner_setup_files(root, workspace_files, sources, tests, |_, _, path| {
        snapshot
            .resolve_module(path)
            .map(|file| snapshot.files[file].0.to_string())
    });
    // Tests of one file are contiguous and share one list.
    let mut searches = Vec::new();
    let mut start = 0;
    while start < tests.len() {
        let file = &tests[start].file;
        let end = tests[start..]
            .iter()
            .position(|test| test.file != *file)
            .map_or(tests.len(), |offset| start + offset);
        let test_file = normalized_path(file);
        let setup = setup_files
            .iter()
            .filter(|(config_dir, _)| dir_contains(config_dir, &test_file))
            .flat_map(|(_, files)| files)
            .filter_map(|file| snapshot.position(file))
            .collect();
        searches.push(LoadSearch::new(
            start..end,
            snapshot.position(&test_file),
            setup,
        ));
        start = end;
    }
    find_loaded_writes(&mut snapshot, &mut searches, &statics, workers);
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

/// Whether `name` stands in `source` as a whole identifier.
fn names_member(source: &str, name: &str) -> bool {
    source.match_indices(name).any(|(start, _)| {
        !source[..start].ends_with(is_javascript_identifier_char)
            && !source[start + name.len()..].starts_with(is_javascript_identifier_char)
    })
}

fn may_load(source: &str) -> bool {
    source.contains("import") || source.contains("require") || source.contains("from")
}

impl LoadSearch {
    /// A test file outside the snapshot has no source, so it loads nothing.
    fn new(tests: std::ops::Range<usize>, test_file: Option<usize>, setup: Vec<usize>) -> Self {
        let mut seen: HashSet<usize> = test_file.into_iter().collect();
        Self {
            tests,
            frontier: test_file.into_iter().collect(),
            setup: setup
                .into_iter()
                .filter(|&file| seen.insert(file))
                .collect(),
            seen,
            written: BTreeSet::new(),
        }
    }

    /// Read one hop: collect the frontier's writes, then move to the files it
    /// loads. The test file's own writes are already in its extraction facts
    /// and are not repeated.
    fn advance(
        &mut self,
        snapshot: &Snapshot<'_>,
        entries: &HashMap<usize, Vec<String>>,
        hop: usize,
    ) {
        let mut next = std::mem::take(&mut self.setup);
        for file in std::mem::take(&mut self.frontier) {
            let Some(found) = &snapshot.facts[file] else {
                continue;
            };
            if hop > 0 {
                self.written.extend(found.prototype_writes.iter().cloned());
                self.written
                    .extend(entries.get(&file).into_iter().flatten().cloned());
            }
            if hop == MAX_LOAD_HOPS {
                continue;
            }
            for &loaded in found.loads.iter().flatten() {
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

/// Fill each search's `written` with the replacement entries of the modules
/// its test file and setup files load, within the hop and file bounds: a
/// prototype member by name, a changed static method as `Holder.member@file`.
fn find_loaded_writes(
    snapshot: &mut Snapshot<'_>,
    searches: &mut [LoadSearch],
    statics: &BTreeMap<String, BTreeSet<String>>,
    workers: usize,
) {
    let mut entries: HashMap<usize, Vec<String>> = HashMap::new();
    for hop in 0..=MAX_LOAD_HOPS {
        let frontier: BTreeSet<usize> = searches
            .iter()
            .flat_map(|search| search.frontier.iter().copied())
            .collect();
        let needed: Vec<usize> = frontier
            .iter()
            .copied()
            .filter(|&file| snapshot.facts[file].is_none())
            // Only writes count on the last hop. Files that spell `prototype`
            // or a changed static method are read already; another needs an
            // escape to name one.
            .filter(|&file| hop < MAX_LOAD_HOPS || snapshot.files[file].1.contains('\\'))
            .collect();
        snapshot.read(&needed, workers);
        if hop > 0 {
            for file in frontier {
                if let Entry::Vacant(entry) = entries.entry(file) {
                    entry.insert(static_entries(snapshot, statics, file));
                }
            }
        }
        for search in &mut *searches {
            search.advance(snapshot, &entries, hop);
        }
    }
}

/// The replacement entries of the static writes in `file`. A write has none
/// when the written object comes from a module that leads to no owner of the
/// member.
fn static_entries(
    snapshot: &mut Snapshot<'_>,
    statics: &BTreeMap<String, BTreeSet<String>>,
    file: usize,
) -> Vec<String> {
    let writes: Vec<StaticWrite> = snapshot.facts[file]
        .iter()
        .flat_map(|found| &found.static_writes)
        .filter(|write| statics.contains_key(&write.member))
        .cloned()
        .collect();
    let mut reaches: HashMap<&str, Reach> = HashMap::new();
    let mut entries = Vec::new();
    for write in &writes {
        let StaticWrite {
            holder,
            member,
            source,
        } = write;
        let reach = reaches
            .entry(source)
            .or_insert_with(|| specifier_reach(snapshot, file, source));
        let reached: Vec<&String> = statics
            .get(member)
            .into_iter()
            .flatten()
            .filter(|owner| {
                snapshot
                    .position(owner)
                    .is_some_and(|owner| reach.files.contains(&owner))
            })
            .collect();
        if reached.is_empty() && !reach.open {
            continue;
        }
        if reached.is_empty() {
            entries.push(format!("{holder}.{member}{HOLDER_FILE}"));
        } else {
            entries.extend(
                reached
                    .iter()
                    .map(|owner| format!("{holder}.{member}{HOLDER_FILE}{owner}")),
            );
        }
    }
    entries
}

/// The files `specifier`, written in `file`, leads to: the module it names
/// and what that module loads, directly or not.
fn specifier_reach(snapshot: &mut Snapshot<'_>, file: usize, specifier: &str) -> Reach {
    let Some(target) = is_relative_specifier(specifier)
        .then(|| join_normalized(parent_dir(snapshot.files[file].0), specifier))
        .flatten()
        .and_then(|path| snapshot.resolve_module(&path))
    else {
        return Reach {
            files: HashSet::new(),
            open: true,
        };
    };
    let mut reach = Reach::default();
    reach.files.insert(target);
    let mut pending = vec![target];
    while let Some(current) = pending.pop() {
        if snapshot.facts[current].is_none() {
            snapshot.read(&[current], 1);
        }
        let Some(found) = &snapshot.facts[current] else {
            continue;
        };
        reach.open |= found.opaque;
        for loaded in &found.loads {
            match *loaded {
                Some(loaded) if reach.files.contains(&loaded) => {}
                Some(loaded) if reach.files.len() < MAX_LOADED_FILES => {
                    reach.files.insert(loaded);
                    pending.push(loaded);
                }
                _ => reach.open = true,
            }
        }
    }
    reach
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
                .map(|specifier| {
                    join_normalized(dir, specifier).and_then(|path| self.resolve_module(&path))
                })
                .collect(),
            opaque: facts.opaque,
            prototype_writes: facts.prototype_writes,
            static_writes: facts.static_writes,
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

/// Loads and imported-class writes of one module. Empty when it has syntax
/// errors; `Err` when the parse was refused or its worker failed.
fn module_facts(file: &str, source: &str) -> Result<ModuleFacts, String> {
    if !may_load(source) {
        return Ok(ModuleFacts::default());
    }
    parse_on_worker(Path::new(file), source, |file, source, allocator| {
        let ret = Parser::new(allocator, source, source_type_for(file)).parse();
        if !ret.errors.is_empty() {
            return ModuleFacts {
                opaque: true,
                ..ModuleFacts::default()
            };
        }
        let imports = extract_imports_for_test_file(&ret.program.body);
        // Bindings are collected before any write is read, so a write that
        // comes before its `require` declaration in source order (a hoisted
        // function, a helper declared above the loader) still counts.
        let mut bindings = RequireBindings::default();
        for import in &imports {
            bindings.bind(&import.local, exported_name(import), &import.source);
        }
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

/// The exported name `import` binds, when the statement shows one. A
/// namespace (`import * as lib`) is not the default export: it holds a class
/// only when it carries the class's name. A whole-module `require` is recorded
/// as a namespace that imports `default`, and can be the class.
fn exported_name(import: &TypeScriptImport) -> Option<String> {
    if import.namespace && import.imported.is_none() {
        return Some(import.local.clone());
    }
    import.imported.clone().filter(|name| name != "default")
}

/// First pass: every local name bound from `require('<literal>')` or
/// `await import('<literal>')`, at any depth, on top of the top-level import
/// records. Scopes are not tracked, so a name bound in two functions holds
/// both.
#[derive(Default)]
struct RequireBindings {
    names: BTreeMap<String, Vec<Binding>>,
}

impl RequireBindings {
    /// Record a binding. A named one replaces an unnamed one of the same
    /// module, which is the same declaration read less closely.
    fn bind(&mut self, local: &str, exported: Option<String>, source: &str) {
        let held = self.names.entry(local.to_string()).or_default();
        if exported.is_some() {
            held.retain(|binding| binding.exported.is_some() || binding.source != source);
        } else if held.iter().any(|binding| binding.source == source) {
            return;
        }
        let binding = Binding {
            exported,
            source: source.to_string(),
        };
        if !held.contains(&binding) {
            held.push(binding);
        }
    }
}

impl<'a> Visit<'a> for RequireBindings {
    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        // `const { Cart } = require('./cart')` or `const Cart =
        // require('./cart').Cart` inside a function: the top-level import
        // records do not hold it.
        if let Some(init) = declarator.init.as_ref()
            && let Some(source) = literal_require_source(init)
        {
            for identifier in declarator.id.get_binding_identifiers() {
                self.bind(&identifier.name, None, source);
            }
            match &declarator.id {
                // `const D = require('./cart').Cart`
                BindingPattern::BindingIdentifier(local) => {
                    if let Expression::StaticMemberExpression(member) = init.get_inner_expression()
                        && member.property.name != "default"
                    {
                        self.bind(&local.name, Some(member.property.name.to_string()), source);
                    }
                }
                // `const { Cart: D } = require('./cart')`
                BindingPattern::ObjectPattern(pattern) => {
                    for property in &pattern.properties {
                        if let Some(key) = property.key.static_name()
                            && key != "default"
                            && let BindingPattern::BindingIdentifier(local) = &property.value
                        {
                            self.bind(&local.name, Some(key.to_string()), source);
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
    /// scopes are not tracked, and a wider reading can only withhold.
    imported: BTreeMap<String, Vec<Binding>>,
    facts: ModuleFacts,
}

impl Reader {
    fn load(&mut self, specifier: &str) {
        if !is_relative_specifier(specifier) {
            self.facts.opaque |= !specifier.starts_with("node:");
        } else if !self.facts.loads.iter().any(|s| s == specifier) {
            self.facts.loads.push(specifier.to_string());
        }
    }

    /// Load the module `specifier` names, when it is a literal.
    fn load_expression(&mut self, specifier: Option<&Expression<'_>>) {
        match specifier.and_then(literal_text) {
            Some(specifier) => self.load(specifier),
            None => self.facts.opaque = true,
        }
    }

    /// What a write to a member of `object` replaces, read through
    /// parentheses and TypeScript casts, when `object` is a chain
    /// `ROOT[.member]*` with an imported `ROOT`: the prototype when the chain
    /// ends in `.prototype`, else the exported object it names.
    fn imported_target(&self, object: &Expression<'_>) -> Option<Target> {
        let mut last: Option<String> = None;
        let mut current = object.get_inner_expression();
        loop {
            match current {
                Expression::Identifier(root) => {
                    let held = self.imported.get(root.name.as_str())?;
                    return Some(Target::through(last, &root.name, held));
                }
                Expression::StaticMemberExpression(member) => {
                    last.get_or_insert_with(|| member.property.name.to_string());
                    current = member.object.get_inner_expression();
                }
                // `(await import('./cart')).Cart.total = ...`
                loaded => {
                    let module = Binding {
                        exported: None,
                        source: literal_require_source(loaded)?.to_string(),
                    };
                    return Some(Target::through(last, "", &[module]));
                }
            }
        }
    }

    fn write(&mut self, target: &Target, name: &str) {
        match target {
            Target::Prototype => {
                self.facts.prototype_writes.insert(name.to_string());
            }
            Target::Object(held) => {
                for (holder, source) in held {
                    self.facts.static_writes.insert(StaticWrite {
                        holder: holder.clone(),
                        member: name.to_string(),
                        source: source.clone(),
                    });
                }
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
        if let Some(key) = call
            .arguments
            .get(1)
            .and_then(Argument::as_expression)
            .and_then(literal_text)
        {
            self.write(target, key);
        }
    }
}

/// What a member write changes.
enum Target {
    /// The prototype of an imported class.
    Prototype,
    /// The imported object itself: each exported name it can hold (see
    /// [`UNNAMED_HOLDER`]) with the specifier it comes from.
    Object(Vec<(String, String)>),
}

impl Target {
    /// The target of a chain on the imported `local` that ends in the member
    /// `last`, or on `local` itself.
    fn through(last: Option<String>, local: &str, held: &[Binding]) -> Self {
        if last.as_deref() == Some("prototype") {
            return Self::Prototype;
        }
        Self::Object(
            held.iter()
                .map(|binding| {
                    let holder = match (&last, &binding.exported) {
                        (Some(member), _) if member != "default" => member.clone(),
                        (None, Some(exported)) => exported.clone(),
                        _ => format!("{UNNAMED_HOLDER}{local}"),
                    };
                    (holder, binding.source.clone())
                })
                .collect(),
        )
    }
}

/// The text of a string literal, or of a template literal without `${..}`.
fn literal_text<'e>(expression: &'e Expression<'_>) -> Option<&'e str> {
    match expression.get_inner_expression() {
        Expression::StringLiteral(text) => Some(text.value.as_str()),
        Expression::TemplateLiteral(text) => text.single_quasi().map(|text| text.as_str()),
        _ => None,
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
        self.load_expression(Some(&import.source));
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
                if let Some(key) = literal_text(&member.expression)
                    && let Some(target) = self.imported_target(&member.object)
                {
                    self.write(&target, key);
                }
            }
            _ => {}
        }
        walk::walk_assignment_expression(self, assign);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        match call.callee.get_inner_expression() {
            Expression::Identifier(callee) if callee.name == "require" => {
                self.load_expression(call.arguments.first().and_then(Argument::as_expression));
            }
            // `jest.requireActual('./cart')` is not followed.
            Expression::StaticMemberExpression(callee)
                if matches!(
                    callee.property.name.as_str(),
                    "requireActual" | "importActual" | "require"
                ) =>
            {
                self.facts.opaque = true;
            }
            _ => {}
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

/// The specifier of `require('<literal>')`, `await import('<literal>')` or a
/// member read off either.
fn literal_require_source<'e>(expression: &'e Expression<'_>) -> Option<&'e str> {
    let mut current = expression.get_inner_expression();
    loop {
        match current {
            Expression::StaticMemberExpression(member) => {
                current = member.object.get_inner_expression();
            }
            Expression::AwaitExpression(awaited) => {
                let Expression::ImportExpression(import) = awaited.argument.get_inner_expression()
                else {
                    return None;
                };
                return literal_text(&import.source);
            }
            Expression::CallExpression(call) => {
                return match (
                    call.callee.get_inner_expression(),
                    call.arguments.as_slice(),
                ) {
                    (Expression::Identifier(callee), [source]) if callee.name == "require" => {
                        source.as_expression().and_then(literal_text)
                    }
                    _ => None,
                };
            }
            _ => return None,
        }
    }
}

#[cfg(test)]
mod tests;
