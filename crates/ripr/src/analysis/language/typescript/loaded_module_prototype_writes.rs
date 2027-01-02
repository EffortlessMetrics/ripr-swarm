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
//! A member of an exported object (`export const api = { run }`, or an object
//! default export) is replaced the same way (`api.run = ...` in a file the
//! test loads, #22827). For such an object any use of the import other than
//! `api.member` counts as a write of every member ([`ANY_MEMBER`]): the module
//! may hand the object to code that replaces one.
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

use super::fact_prefetch::{map_in_parallel, workers};
use super::method_replacement_guard::REPLACEMENT_CALLS;
use super::owners::extract_imports_for_test_file;
use super::parse::parse_on_worker;
use super::paths::{is_relative_specifier, normalized_path};
use super::related_tests::{import_source_matches_owner, is_javascript_identifier_char};
use super::setup_file_mocks::{
    dir_contains, join_normalized, module_file_candidates, parent_dir, runner_setup_files,
};
use super::source_type_for;
use super::tsconfig::TsAliasMap;
use super::types::{DEFAULT_OBJECT, Shared, TypeScriptImport, TypeScriptOwner, TypeScriptTest};
use crate::domain::OwnerKind;
use oxc_ast::ast::{
    Argument, AssignmentExpression, AssignmentTarget, BindingPattern, CallExpression,
    ComputedMemberExpression, ExportAllDeclaration, ExportNamedDeclaration, Expression,
    IdentifierReference, ImportDeclaration, ImportExpression, ObjectPropertyKind, PropertyKey,
    StaticMemberExpression, UnaryExpression, UnaryOperator, VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Relative-load hops followed from a test file.
const MAX_LOAD_HOPS: usize = 4;
/// Files visited per test file: what it loads, directly or not.
const MAX_LOADED_FILES: usize = 256;

/// Marks the holder of a static write whose exported name the writing module
/// does not show (a default import, a whole-module `require`). The local name
/// follows the mark: `*Cart`.
const UNNAMED_HOLDER: char = '*';
/// In the entry of a write a loaded module makes, separates the member from
/// the owner file the written binding leads to: `Cart.total@src/cart.ts`. The
/// file is empty when the binding cannot be followed. An entry without it was
/// written in the test file.
const HOLDER_FILE: char = '@';

/// Stands for the member of an object that a module uses as a whole.
const ANY_MEMBER: &str = "*";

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

/// The facts of one module and where its loads lead.
struct Module {
    facts: ModuleFacts,
    /// The source each of `facts.loads` names, in their order. Resolved once:
    /// the module is reached from every test file that loads it.
    loaded: OnceCell<Vec<Option<String>>>,
}

impl Module {
    fn new(facts: ModuleFacts) -> Rc<Self> {
        Rc::new(Self {
            facts,
            loaded: OnceCell::new(),
        })
    }

    fn loaded(&self, sources: &HashMap<String, &String>, file: &str) -> &[Option<String>] {
        self.loaded.get_or_init(|| {
            #[cfg(test)]
            LOADS_RESOLVED.with(|count| count.set(count.get() + 1));
            let dir = parent_dir(file);
            self.facts
                .loads
                .iter()
                .map(|specifier| {
                    join_normalized(dir, specifier)
                        .and_then(|path| resolve_in_snapshot(sources, &path))
                })
                .collect()
        })
    }
}

#[cfg(test)]
thread_local! {
    /// Modules whose loads were resolved on this thread.
    static LOADS_RESOLVED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// One member written on an imported object.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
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

/// The files a module leads to through its loads.
#[derive(Default)]
struct Reach {
    files: BTreeSet<String>,
    /// A load on the way is not followed, so the list may be incomplete.
    open: bool,
}

/// The members the diff can change that another module can replace: static
/// methods, and functions an exported object holds.
#[derive(Default)]
struct ChangedMembers {
    /// The files that declare one, by member name.
    files: BTreeMap<String, BTreeSet<String>>,
    /// The static methods among them.
    statics: BTreeSet<(String, String)>,
    /// The exported objects ([`DEFAULT_OBJECT`] included), with their files.
    objects: BTreeMap<String, BTreeSet<String>>,
}

impl ChangedMembers {
    fn of(owners: &[TypeScriptOwner], changed_paths: &[String]) -> Self {
        let mut members = Self::default();
        for owner in owners {
            let is_static = owner.owner_kind == OwnerKind::ClassMethod;
            if !is_static && owner.default_object_keys.is_empty() {
                continue;
            }
            let file = normalized_path(&owner.file);
            if !changed_paths.contains(&file) {
                continue;
            }
            if is_static {
                members.declare(&owner.name, &file);
                members.statics.insert((owner.name.clone(), file.clone()));
            }
            for (object, key) in owner.object_keys() {
                members.declare(key, &file);
                members
                    .objects
                    .entry(object.to_string())
                    .or_default()
                    .insert(file.clone());
            }
        }
        members
    }

    fn declare(&mut self, name: &str, file: &str) {
        self.files
            .entry(name.to_string())
            .or_default()
            .insert(file.to_string());
    }

    /// Whether `write` in `file` is on an object of its own: the siblings that
    /// may do that are read with the object (`unsafe_siblings`).
    fn is_own(&self, write: &StaticWrite, file: &str) -> bool {
        self.files_of(write)
            .is_some_and(|files| files.contains(file))
            && !self
                .statics
                .contains(&(write.member.clone(), file.to_string()))
    }

    /// The files whose member `write` may replace.
    fn files_of(&self, write: &StaticWrite) -> Option<&BTreeSet<String>> {
        if write.member != ANY_MEMBER {
            return self.files.get(&write.member);
        }
        if !write.holder.starts_with(UNNAMED_HOLDER) {
            return self.objects.get(&write.holder);
        }
        // Any default import can be used as a whole: only one of a module with
        // the name of an owner's file is followed.
        let module = module_name(&write.source);
        self.objects
            .get(DEFAULT_OBJECT)
            .filter(|files| files.iter().any(|file| module_name(file) == module))
    }

    /// Whether the text of a module can hold a write of one.
    fn may_be_written_in(&self, source: &str) -> bool {
        self.files.keys().any(|name| names_member(source, name))
            || self.objects.iter().any(|(object, files)| {
                if object == DEFAULT_OBJECT {
                    files
                        .iter()
                        .any(|file| names_member(source, module_name(file)))
                } else {
                    names_member(source, object)
                }
            })
    }
}

/// `api` for `src/api.ts`, `./api`, `src/api/index.ts` and `./api/index`.
fn module_name(path: &str) -> &str {
    let mut segments = path
        .rsplit('/')
        .map(|segment| segment.split_once('.').map_or(segment, |(stem, _)| stem));
    match segments.next() {
        Some("index") => segments.next().unwrap_or("index"),
        Some(stem) => stem,
        None => path,
    }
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

/// Whether a module the test file loads may replace the member of the exported
/// `object` that holds `owner` (#22827). A write through a binding that cannot
/// be followed is judged by the name of the object alone.
pub(crate) fn object_member_replaced(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    object: &str,
) -> bool {
    let file = normalized_path(&owner.file);
    test.member_replacements_in_file.iter().any(|entry| {
        let Some((holder, written)) = entry.split_once('.') else {
            return false;
        };
        let Some((member, written_file)) = written.split_once(HOLDER_FILE) else {
            return false;
        };
        let followed = !written_file.is_empty();
        let named = if object == DEFAULT_OBJECT {
            followed && holder.starts_with(UNNAMED_HOLDER)
        } else {
            holder == object
        };
        named
            && (!followed || written_file == file)
            && owner
                .object_keys()
                .any(|(held, key)| held == object && (member == ANY_MEMBER || member == key))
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
    let changed = ChangedMembers::of(owners, changed_paths);
    let may_write = |source: &str| {
        may_write_prototype(source) || (may_load(source) && changed.may_be_written_in(source))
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
    let mut facts: HashMap<String, Rc<Module>> = HashMap::new();
    let mut writers = false;
    // Every candidate is parsed on every run, so they are read on several
    // threads; each result depends on that one file only.
    let candidates: Vec<(&String, &String)> = by_normalized
        .iter()
        .filter(|(_, source)| may_write(source))
        .map(|(file, source)| (file, *source))
        .collect();
    let read = map_in_parallel(&candidates, workers(), |(file, source)| {
        module_facts(file, source)
    });
    for ((file, _), found) in candidates.into_iter().zip(read) {
        writers |= !found.prototype_writes.is_empty()
            || found
                .static_writes
                .iter()
                .any(|write| changed.files_of(write).is_some());
        facts.insert(file.clone(), Module::new(found));
    }
    if !writers {
        return;
    }
    let setup_files =
        runner_setup_files(root, workspace_files, sources, tests, |_, sources, path| {
            resolve_in_snapshot(sources, path)
        });
    let mut entries: HashMap<String, Vec<String>> = HashMap::new();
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
        let written = loaded_writes(
            &by_normalized,
            &mut facts,
            &mut entries,
            &test_file,
            setup,
            &changed,
        );
        let mut merged: Vec<String> = tests[start].member_replacements_in_file.to_vec();
        let mut changed = false;
        for name in written {
            // The module does more than assign the member (#23432).
            let assigned = format!("{}{name}", super::tests_extract::MEMBER_ONLY_ASSIGNED);
            let before = merged.len();
            merged.retain(|entry| *entry != assigned);
            changed |= merged.len() != before;
            if !merged.contains(&name) {
                merged.push(name);
                changed = true;
            }
        }
        if changed {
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

/// The replacement entries of the modules `test_file` and its `setup` files
/// load, within the hop and file bounds: a prototype member by name, a
/// changed static method or object member as `Holder.member@file`. The test file's own writes are
/// already in its extraction facts and are not repeated.
fn loaded_writes(
    sources: &HashMap<String, &String>,
    facts: &mut HashMap<String, Rc<Module>>,
    entries: &mut HashMap<String, Vec<String>>,
    test_file: &str,
    setup: Vec<String>,
    changed: &ChangedMembers,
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
            let module = facts_for(sources, facts, &file);
            let found = &module.facts;
            if hop > 0 {
                written.extend(found.prototype_writes.iter().cloned());
                if !entries.contains_key(&file) {
                    let of_file = static_entries(sources, facts, changed, &file, found);
                    entries.insert(file.clone(), of_file);
                }
                written.extend(entries.get(&file).into_iter().flatten().cloned());
            }
            if hop == MAX_LOAD_HOPS {
                continue;
            }
            for loaded in module.loaded(sources, &file).iter().flatten() {
                if seen.len() >= MAX_LOADED_FILES {
                    break;
                }
                if seen.insert(loaded.clone()) {
                    next.push(loaded.clone());
                }
            }
        }
        frontier = std::mem::take(&mut next);
    }
    written
}

/// The replacement entries of the static writes in `file`. A write has none
/// when the written object comes from a module that leads to no owner of the
/// member.
fn static_entries(
    sources: &HashMap<String, &String>,
    facts: &mut HashMap<String, Rc<Module>>,
    changed: &ChangedMembers,
    file: &str,
    found: &ModuleFacts,
) -> Vec<String> {
    let mut reaches: HashMap<&str, Reach> = HashMap::new();
    let mut entries = Vec::new();
    for write in &found.static_writes {
        if changed.is_own(write, file) {
            continue;
        }
        let StaticWrite {
            holder,
            member,
            source,
        } = write;
        let Some(owner_files) = changed.files_of(write) else {
            continue;
        };
        let reach = reaches
            .entry(source)
            .or_insert_with(|| specifier_reach(sources, facts, file, source));
        let reached: Vec<&String> = owner_files.intersection(&reach.files).collect();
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
fn specifier_reach(
    sources: &HashMap<String, &String>,
    facts: &mut HashMap<String, Rc<Module>>,
    file: &str,
    specifier: &str,
) -> Reach {
    let Some(target) = is_relative_specifier(specifier)
        .then(|| join_normalized(parent_dir(file), specifier))
        .flatten()
        .and_then(|path| resolve_in_snapshot(sources, &path))
    else {
        return Reach {
            files: BTreeSet::new(),
            open: true,
        };
    };
    let mut reach = Reach::default();
    reach.files.insert(target.clone());
    let mut pending = vec![target];
    while let Some(current) = pending.pop() {
        let module = facts_for(sources, facts, &current);
        reach.open |= module.facts.opaque;
        for loaded in module.loaded(sources, &current) {
            match loaded {
                Some(loaded) if reach.files.contains(loaded) => {}
                Some(loaded) if reach.files.len() < MAX_LOADED_FILES => {
                    reach.files.insert(loaded.clone());
                    pending.push(loaded.clone());
                }
                _ => reach.open = true,
            }
        }
    }
    reach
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
    facts: &mut HashMap<String, Rc<Module>>,
    file: &str,
) -> Rc<Module> {
    if let Some(found) = facts.get(file) {
        return Rc::clone(found);
    }
    let found = Module::new(
        sources
            .get(file)
            .map(|source| module_facts(file, source))
            .unwrap_or_default(),
    );
    facts.insert(file.to_string(), Rc::clone(&found));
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
    .unwrap_or_default()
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

    /// `expression` is an imported object, or one an imported module holds.
    fn is_imported_name(&self, expression: &Expression<'_>) -> bool {
        matches!(expression.get_inner_expression(), Expression::Identifier(name)
            if self.imported.contains_key(name.name.as_str()))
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

    /// The literal members `call` writes on its first argument. True when it
    /// names all it replaces.
    fn called_writes(&mut self, call: &CallExpression<'_>) -> bool {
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
            _ => return false,
        };
        let Some(target) = call
            .arguments
            .first()
            .and_then(Argument::as_expression)
            .and_then(|target| self.imported_target(target))
        else {
            return false;
        };
        match (receiver, callee) {
            (Some("Object"), "assign") => {
                let mut read = true;
                for argument in call.arguments.iter().skip(1) {
                    read &= self.object_literal_keys(&target, argument);
                }
                return read;
            }
            (Some("Object"), "defineProperties") => {
                return call
                    .arguments
                    .get(1)
                    .is_some_and(|argument| self.object_literal_keys(&target, argument));
            }
            (Some("Object" | "Reflect"), "defineProperty") | (Some("Reflect"), "set") => {
                return self.literal_key(&target, call);
            }
            // `text.replace(pattern, 'total')` and other methods called
            // `method` replace no member.
            (receiver, "method") if receiver != Some("mock") => {}
            (_, "replace") if call.arguments.len() < 3 => {}
            (_, callee) if REPLACEMENT_CALLS.contains(&callee) => {
                return self.literal_key(&target, call);
            }
            _ => {}
        }
        false
    }

    /// The member a string literal in second place names.
    fn literal_key(&mut self, target: &Target, call: &CallExpression<'_>) -> bool {
        let key = call
            .arguments
            .get(1)
            .and_then(Argument::as_expression)
            .and_then(literal_text);
        if let Some(key) = key {
            self.write(target, key);
        }
        key.is_some()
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
        if self.called_writes(call) {
            // The object in first place is only written at those members.
            self.visit_expression(&call.callee);
            for argument in call.arguments.iter().skip(1) {
                self.visit_argument(argument);
            }
        } else {
            walk::walk_call_expression(self, call);
        }
    }

    /// `api.member` and `api["member"]` use one member. Every other use of the name reaches
    /// [`Self::visit_identifier_reference`].
    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        if !self.is_imported_name(&member.object) {
            walk::walk_static_member_expression(self, member);
        }
    }

    fn visit_computed_member_expression(&mut self, member: &ComputedMemberExpression<'a>) {
        if self.is_imported_name(&member.object) && literal_text(&member.expression).is_some() {
            return;
        }
        walk::walk_computed_member_expression(self, member);
    }

    fn visit_unary_expression(&mut self, unary: &UnaryExpression<'a>) {
        if unary.operator == UnaryOperator::Delete
            && let Expression::StaticMemberExpression(member) =
                unary.argument.get_inner_expression()
            && let Some(target) = self.imported_target(&member.object)
        {
            self.write(&target, member.property.name.as_str());
        }
        walk::walk_unary_expression(self, unary);
    }

    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        if let Some(held) = self.imported.get(name.name.as_str()) {
            let target = Target::through(None, &name.name, held);
            self.write(&target, ANY_MEMBER);
        }
    }
}

impl Reader {
    /// The static keys of an object-literal argument. True when it has no
    /// other key.
    fn object_literal_keys(&mut self, target: &Target, argument: &Argument<'_>) -> bool {
        let Some(Expression::ObjectExpression(object)) = argument
            .as_expression()
            .map(Expression::get_inner_expression)
        else {
            return false;
        };
        let mut read = true;
        for property in &object.properties {
            let ObjectPropertyKind::ObjectProperty(property) = property else {
                read = false;
                continue;
            };
            match &property.key {
                PropertyKey::StaticIdentifier(key) if !property.computed => {
                    self.write(target, key.name.as_str());
                }
                PropertyKey::StringLiteral(key) => self.write(target, key.value.as_str()),
                _ => read = false,
            }
        }
        read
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
