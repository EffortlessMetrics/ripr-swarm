//! Tests that run a changed function through other code of their file
//! (#23080): a helper in a base class, `setUp`, a value at the top of the
//! file, `g = partial(f, 1)`, a helper of another test module.
//!
//! The relations of `related_tests.rs` follow the calls a test's own body
//! spells and a few helper forms. Where they find no test, this reading walks
//! by name from the changed function over the definitions of the test file to
//! a test that uses one. It shows only that the test may run the function, so
//! the finding says "cannot tell" and names the way; it never earns credit.

use super::*;
use crate::analysis::diff::ChangedFile;
use crate::analysis::language::python::test_activation::never_runs;
use rustpython_parser::ast::{ExprContext, Keyword};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

/// The test file that may run a changed function, and the name in it that
/// leads there.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct TestFileReach {
    pub(crate) file: PathBuf,
    pub(crate) through: String,
}

/// Methods a test framework runs around the tests of a class.
const CLASS_HOOKS: [&str; 7] = [
    "setUp",
    "setUpClass",
    "asyncSetUp",
    "setup_method",
    "setup_class",
    "tearDown",
    "teardown_method",
];

/// Functions a test framework runs around the tests of a file.
const FILE_HOOKS: [&str; 3] = ["setUpModule", "setup_module", "setup_function"];

#[cfg(test)]
thread_local! {
    /// Candidate definitions checked for a use or a framework hook on this thread.
    static LEAD_CHECKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Sets `test_file_reach` on each top-level function with a changed line. Only
/// a finding without a related test reads it.
pub(in crate::analysis::language::python) fn mark_test_file_reach(
    owners: &mut [PythonOwner],
    changed: &[&ChangedFile],
    sources: &HashMap<PathBuf, String>,
    tests: &[PythonTest],
) {
    let asked = |owner: &PythonOwner| {
        owner.class_path.is_empty()
            && owner.owner_kind == Some(OwnerKind::Function)
            && changed
                .iter()
                .filter(|file| file.path == owner.file)
                .flat_map(|file| file.added_lines.iter().chain(&file.removed_lines))
                // A removed line sits before the line now in its place.
                .any(|line| (owner.start_line..=owner.end_line + 1).contains(&line.new_side_line))
    };
    let names: HashSet<String> = owners
        .iter()
        .filter(|owner| asked(owner))
        .map(|owner| owner.name.clone())
        .collect();
    // One read of each test file for all the functions of a large change.
    let is_word = |c: char| c == '_' || c.is_alphanumeric();
    let mut mentions: HashMap<&str, BTreeSet<&Path>> = HashMap::new();
    if names.is_empty() {
        return;
    }
    for (file, source) in sources.iter().filter(|(file, _)| is_test_file(file)) {
        for word in source.split(|c| !is_word(c)) {
            if let Some(name) = names.get(word) {
                mentions.entry(name).or_default().insert(file);
            }
        }
    }
    let modules = Modules::of(sources);
    let read = Files::default();
    for owner in owners.iter_mut().filter(|owner| asked(owner)) {
        let Some(files) = mentions.get(owner.name.as_str()) else {
            continue;
        };
        owner.test_file_reach = test_file_reach(owner, files, sources, tests, &modules, &read);
    }
}

/// The first test file, by path, of `files` that may run `owner` this way.
fn test_file_reach(
    owner: &PythonOwner,
    files: &BTreeSet<&Path>,
    sources: &HashMap<PathBuf, String>,
    tests: &[PythonTest],
    modules: &Modules<'_>,
    read: &Files,
) -> Option<TestFileReach> {
    for file in files.iter().copied().filter(|file| *file != owner.file) {
        let Some(source) = sources.get(file) else {
            continue;
        };
        if replaces(source, &owner.name) {
            continue;
        }
        let Some(names) = read.definitions_of(file, source) else {
            continue;
        };
        let Some(aliases) = names_given(file, &names.imports, owner, modules) else {
            continue;
        };
        let locals: BTreeSet<String> = aliases
            .into_iter()
            .chain(std::iter::once(owner.name.clone()))
            .collect();
        let nothing = BTreeSet::new();
        let names = Leading::to(&names, locals, &nothing);
        if let Some(through) = names.used_by_a_test(file, tests) {
            return Some(TestFileReach {
                file: file.to_path_buf(),
                through,
            });
        }
        if tests.iter().any(|test| test.file == *file) {
            continue;
        }
        // `tests/helpers.py` holds no test: read the files that import it.
        let helpers = names.leading_top_level();
        if helpers.is_empty() {
            continue;
        }
        if let Some(found) = imported_reach(file, &helpers, sources, tests, modules, read) {
            return Some(found);
        }
    }
    None
}

/// A test file that uses one of `helpers`, functions of the module `from`, each
/// with whether it asserts something.
fn imported_reach(
    from: &Path,
    helpers: &BTreeMap<String, bool>,
    sources: &HashMap<PathBuf, String>,
    tests: &[PythonTest],
    modules: &Modules<'_>,
    read: &Files,
) -> Option<TestFileReach> {
    let is_it = |module: &str| {
        let module = module.trim_start_matches('.');
        !module.is_empty() && modules.named(module).any(|(file, _)| file == from)
    };
    for file in read.importers_of(from, sources, &is_it).iter() {
        let Some(source) = sources
            .get(file)
            .filter(|source| helpers.keys().any(|name| mentions_word(source, name)))
        else {
            continue;
        };
        let Some(names) = read.definitions_of(file, source) else {
            continue;
        };
        let mut locals: BTreeMap<String, bool> = BTreeMap::new();
        visit_statements(&names.imports, &mut |stmt| match stmt {
            Stmt::Import(import) if import.names.iter().any(|alias| is_it(&alias.name)) => {
                locals.extend(helpers.clone());
            }
            Stmt::ImportFrom(import) => {
                let source_module = import_source_module(file, import);
                let whole = is_it(&source_module);
                for alias in &import.names {
                    let imported = alias.name.as_str();
                    if whole && let Some(asserts) = helpers.get(imported) {
                        let given = alias.asname.as_ref().unwrap_or(&alias.name);
                        locals.insert(given.to_string(), *asserts);
                    } else if whole && imported == "*"
                        || is_it(&format!("{source_module}.{imported}"))
                    {
                        locals.extend(helpers.clone());
                    }
                }
            }
            _ => {}
        });
        if locals.is_empty() || locals.keys().any(|name| replaces(source, name)) {
            continue;
        }
        let asserting = locals.iter().filter(|(_, asserts)| **asserts);
        let asserting = asserting.map(|(name, _)| name.clone()).collect();
        let names = Leading::to(&names, locals.into_keys().collect(), &asserting);
        let direct = names.used_directly(file, tests);
        if let Some(through) = direct.or_else(|| names.used_by_a_test(file, tests)) {
            return Some(TestFileReach {
                file: file.clone(),
                through,
            });
        }
    }
    None
}

/// Whether the file quotes the name, as `patch("pkg.core.f")` and
/// `monkeypatch.setattr(core, "f", fake)` do, or assigns it on an object: the
/// tests may run a stand-in.
fn replaces(source: &str, name: &str) -> bool {
    let quoted = ['"', '\''].iter().any(|quote| {
        source
            .match_indices(&format!("{name}{quote}"))
            .any(|(at, _)| source[..at].ends_with(['"', '\'', '.', ':']))
    });
    quoted
        || source
            .match_indices(&format!(".{name}"))
            .any(|(at, dotted)| {
                let after = source[at + dotted.len()..].trim_start();
                after.starts_with('=') && !after.starts_with("==")
            })
}

/// One definition of a test file: a function, a method, or an assigned name.
#[derive(Default)]
struct Definition {
    /// Names and attributes of other objects it reads.
    reads: BTreeSet<String>,
    /// What it reads on `self`, `cls` or `super()`.
    own: BTreeSet<String>,
    parameters: Vec<String>,
    /// Whether it asserts something.
    asserts: bool,
    /// A pytest fixture that runs for every test of the file.
    automatic: bool,
    fixture: bool,
}

/// `None` for the class of a top-level definition.
type Key = (Option<String>, String);

/// What was read from the test files so far: a large change asks about the same
/// file once for each of its functions.
#[derive(Default)]
struct Files {
    definitions: RefCell<HashMap<PathBuf, Option<Rc<FileNames>>>>,
    importers: RefCell<HashMap<PathBuf, Rc<Vec<PathBuf>>>>,
}

impl Files {
    /// `None` for a file that does not parse.
    fn definitions_of(&self, file: &Path, source: &str) -> Option<Rc<FileNames>> {
        if let Some(names) = self.definitions.borrow().get(file) {
            return names.clone();
        }
        let names = match parse_module_shared(file, source).ok()?.as_ref() {
            Mod::Module(module) => Some(Rc::new(FileNames::of(&module.body))),
            _ => None,
        };
        let mut definitions = self.definitions.borrow_mut();
        definitions.insert(file.to_path_buf(), names.clone());
        names
    }

    /// The test files that import the module `from`, or a name of it, by path.
    fn importers_of(
        &self,
        from: &Path,
        sources: &HashMap<PathBuf, String>,
        is_it: &dyn Fn(&str) -> bool,
    ) -> Rc<Vec<PathBuf>> {
        if let Some(importers) = self.importers.borrow().get(from) {
            return Rc::clone(importers);
        }
        // `from . import run` does not spell the module of an `__init__.py`.
        let stem = from.file_stem().and_then(|stem| stem.to_str());
        let stem = stem.filter(|stem| *stem != "__init__");
        let mut importers: Vec<PathBuf> = sources
            .iter()
            .filter(|(file, source)| {
                file.as_path() != from
                    && is_test_file(file)
                    && stem.is_none_or(|stem| mentions_word(source, stem))
                    && self
                        .definitions_of(file, source)
                        .is_some_and(|names| names.imports_any(file, is_it))
            })
            .map(|(file, _)| file.clone())
            .collect();
        importers.sort();
        let importers = Rc::new(importers);
        let mut known = self.importers.borrow_mut();
        known.insert(from.to_path_buf(), Rc::clone(&importers));
        importers
    }
}

struct FileNames {
    definitions: BTreeMap<Key, Definition>,
    bases: BTreeMap<String, Vec<String>>,
    /// The definitions that read a name, on any object.
    readers: BTreeMap<String, BTreeSet<Key>>,
    /// Its import statements, wherever they stand.
    imports: Vec<Stmt>,
}

impl FileNames {
    fn of(body: &[Stmt]) -> Self {
        let mut names = Self {
            definitions: BTreeMap::new(),
            bases: BTreeMap::new(),
            readers: BTreeMap::new(),
            imports: Vec::new(),
        };
        visit_statements(body, &mut |stmt| {
            if matches!(stmt, Stmt::Import(_) | Stmt::ImportFrom(_)) {
                names.imports.push(stmt.clone());
            }
        });
        for stmt in body {
            names.define(None, &[], stmt);
            if let Stmt::ClassDef(class) = stmt {
                let bases = class.bases.iter().filter_map(|base| match base {
                    Expr::Name(base) => Some(base.id.to_string()),
                    _ => None,
                });
                names.bases.insert(class.name.to_string(), bases.collect());
                for stmt in &class.body {
                    names.define(Some(class.name.as_str()), &class.decorator_list, stmt);
                }
            }
        }
        for (key, definition) in &names.definitions {
            for read in definition.reads.union(&definition.own) {
                let readers = names.readers.entry(read.clone()).or_default();
                readers.insert(key.clone());
            }
        }
        names
    }

    fn imports_any(&self, file: &Path, is_it: &dyn Fn(&str) -> bool) -> bool {
        self.imports.iter().any(|stmt| match stmt {
            Stmt::Import(import) => import.names.iter().any(|alias| is_it(&alias.name)),
            Stmt::ImportFrom(import) => {
                let module = import_source_module(file, import);
                is_it(&module)
                    || import
                        .names
                        .iter()
                        .any(|alias| is_it(&format!("{module}.{}", alias.name)))
            }
            _ => false,
        })
    }

    /// The definitions that read `name`, each with its key.
    fn readers_of(&self, name: &str) -> impl Iterator<Item = (&Key, &Definition)> {
        self.readers
            .get(name)
            .into_iter()
            .flatten()
            .filter_map(|key| self.definitions.get_key_value(key))
    }

    /// Whether `reader`, of `class`, uses the definition at `key`.
    fn uses(&self, class: Option<&str>, reader: &Definition, (of, name): &Key) -> bool {
        #[cfg(test)]
        LEAD_CHECKS.with(|count| count.set(count.get() + 1));
        let Some(of) = of else {
            return reader.reads.contains(name);
        };
        // `Client().run(1)`, or a class made only to be entered.
        let made =
            reader.reads.contains(of) && (reader.reads.contains(name) || name.starts_with("__"));
        let own = reader.own.contains(name);
        made || own && class.is_some_and(|class| self.related(class, of))
    }

    /// A framework hook or automatic fixture, before checking the test's class.
    fn is_hook(&self, key: &Key) -> bool {
        #[cfg(test)]
        LEAD_CHECKS.with(|count| count.set(count.get() + 1));
        let Some(definition) = self.definitions.get(key) else {
            return false;
        };
        let (class, name) = key;
        definition.automatic
            || match class {
                None => FILE_HOOKS.contains(&name.as_str()),
                Some(_) => CLASS_HOOKS.contains(&name.as_str()),
            }
    }

    fn define(&mut self, class: Option<&str>, class_decorators: &[Expr], stmt: &Stmt) {
        let (names, decorators): (Vec<String>, &[Expr]) = match stmt {
            Stmt::FunctionDef(def) => (vec![def.name.to_string()], &def.decorator_list),
            Stmt::AsyncFunctionDef(def) => (vec![def.name.to_string()], &def.decorator_list),
            Stmt::Assign(assign) => (
                assign
                    .targets
                    .iter()
                    .flat_map(|target| match target {
                        Expr::Tuple(targets) => targets.elts.iter().collect(),
                        target => vec![target],
                    })
                    .filter_map(assigned_name)
                    .collect(),
                &[],
            ),
            Stmt::AnnAssign(assign) => (assigned_name(&assign.target).into_iter().collect(), &[]),
            _ => return,
        };
        for name in names {
            let mut definition = read_definition(stmt);
            for decorator in decorators {
                let (called, keywords): (&Expr, &[Keyword]) = match decorator {
                    Expr::Call(call) => (&call.func, &call.keywords),
                    decorator => (decorator, &[]),
                };
                let fixture = match called {
                    Expr::Name(name) => name.id.as_str() == "fixture",
                    Expr::Attribute(attribute) => attribute.attr.as_str() == "fixture",
                    _ => false,
                };
                definition.fixture |= fixture;
                definition.automatic |= fixture
                    && keywords.iter().any(|keyword| {
                        keyword.arg.as_deref() == Some("autouse") && !is_false(&keyword.value)
                    });
            }
            // A value the test's own table gives hides the definition of that
            // name.
            for decorator in decorators.iter().chain(class_decorators) {
                for given in parametrized(decorator) {
                    definition.reads.remove(&given);
                    definition
                        .parameters
                        .retain(|parameter| *parameter != given);
                }
            }
            // pytest fills the parameter of a test or fixture from the fixture
            // of that name; elsewhere the caller does.
            let filled = definition.fixture || name.starts_with("test");
            for parameter in std::mem::take(&mut definition.parameters) {
                if filled {
                    definition.reads.insert(parameter);
                } else {
                    definition.reads.remove(&parameter);
                }
            }
            // A second definition of the name takes the place of the first.
            self.definitions
                .insert((class.map(str::to_string), name), definition);
        }
    }

    /// Whether one class is the other or inherits from it.
    fn related(&self, left: &str, right: &str) -> bool {
        self.inherits(left, right) || self.inherits(right, left)
    }

    fn inherits(&self, class: &str, from: &str) -> bool {
        let mut open = vec![class];
        let mut seen = BTreeSet::new();
        while let Some(class) = open.pop() {
            if class == from {
                return true;
            }
            if seen.insert(class) {
                open.extend(
                    self.bases
                        .get(class)
                        .into_iter()
                        .flatten()
                        .map(String::as_str),
                );
            }
        }
        false
    }
}

/// The definitions of a file that lead to one of `locals`.
struct Leading<'n> {
    names: &'n FileNames,
    locals: BTreeSet<String>,
    /// Those of `locals` that assert something.
    asserting: &'n BTreeSet<String>,
    leads: BTreeSet<&'n Key>,
    /// For each reader, the first of its uses in `leads` order.
    by_reader: BTreeMap<&'n Key, &'n Key>,
    hooks: Vec<&'n Key>,
}

impl<'n> Leading<'n> {
    fn to(names: &'n FileNames, locals: BTreeSet<String>, asserting: &'n BTreeSet<String>) -> Self {
        let mut leads = BTreeSet::new();
        let mut by_reader = BTreeMap::new();
        let mut open: Vec<&Key> = locals
            .iter()
            .flat_map(|name| names.readers_of(name))
            .filter(|(_, definition)| !definition.reads.is_disjoint(&locals))
            .map(|(key, _)| key)
            .collect();
        while let Some(key) = open.pop() {
            if !leads.insert(key) {
                continue;
            }
            let (class, name) = key;
            // Entering a class spells its name alone.
            let class = class.as_ref().filter(|_| name.starts_with("__"));
            for (reader_key, reader) in std::iter::once(name)
                .chain(class)
                .flat_map(|name| names.readers_of(name))
            {
                if names.uses(reader_key.0.as_deref(), reader, key) {
                    // The walk visits every use, but in stack order. Even a
                    // reader already visited can have an earlier use.
                    let first = by_reader.entry(reader_key).or_insert(key);
                    *first = (*first).min(key);
                    open.push(reader_key);
                }
            }
        }
        let hooks = leads
            .iter()
            .copied()
            .filter(|key| names.is_hook(key))
            .collect();
        Self {
            names,
            locals,
            asserting,
            leads,
            by_reader,
            hooks,
        }
    }

    /// The first definition `reader` uses that leads to the changed function.
    fn next(&self, reader: &Key) -> Option<&'n Key> {
        self.by_reader.get(reader).copied()
    }

    /// The functions that lead there, each with whether it asserts something.
    fn leading_top_level(&self) -> BTreeMap<String, bool> {
        self.leads
            .iter()
            .filter(|(class, _)| class.is_none())
            .map(|key| (key.1.clone(), self.asserting(key)))
            .collect()
    }

    /// The name through which a test of the file may run the function. A test
    /// that names the function itself is the other relations' to judge.
    fn used_by_a_test(&self, file: &Path, tests: &[PythonTest]) -> Option<String> {
        if self.leads.is_empty() {
            return None;
        }
        self.running(file, tests)
            .find_map(|(test, test_key, reader)| {
                let key = self
                    .next(test_key)
                    .or_else(|| self.hook(test_key.0.as_deref()))?;
                (!test.assertions.is_empty() || self.asserts(reader) || self.asserting(key))
                    .then(|| key.1.clone())
            })
    }

    /// The one of `locals` that a test of the file reads itself. As above, the
    /// test or what it reads must assert something.
    fn used_directly(&self, file: &Path, tests: &[PythonTest]) -> Option<String> {
        self.running(file, tests)
            .filter(|(test, _, reader)| !test.assertions.is_empty() || self.asserts(reader))
            .find_map(|(_, _, reader)| reader.reads.intersection(&self.locals).next().cloned())
    }

    fn asserts(&self, definition: &Definition) -> bool {
        definition.asserts || !definition.reads.is_disjoint(self.asserting)
    }

    /// The tests of the file that run, each with its key and definition.
    fn running<'t>(
        &'t self,
        file: &'t Path,
        tests: &'t [PythonTest],
    ) -> impl Iterator<Item = (&'t PythonTest, &'n Key, &'n Definition)> {
        tests
            .iter()
            .filter(move |test| test.file == file && never_runs(test).is_none())
            .filter_map(|test| {
                let class = test.qualified_name.rsplit_once('.').map(|(class, _)| class);
                let key = (class.map(str::to_string), test.name.clone());
                let (key, reader) = self.names.definitions.get_key_value(&key)?;
                Some((test, key, reader))
            })
    }

    /// Code the framework runs around a test of `class` that leads there.
    fn hook(&self, class: Option<&str>) -> Option<&'n Key> {
        self.hooks.iter().copied().find(|(of, _)| match of {
            None => true,
            Some(of) => class.is_some_and(|class| self.names.inherits(class, of)),
        })
    }

    /// Whether the definition at `key` or one it leads through asserts.
    fn asserting(&self, key: &Key) -> bool {
        let mut at = Some(key);
        let mut seen = BTreeSet::new();
        while let Some(key) = at {
            let Some(definition) = self.names.definitions.get(key) else {
                return false;
            };
            if self.asserts(definition) {
                return true;
            }
            if !seen.insert(key) {
                return false;
            }
            at = self.next(key);
        }
        false
    }
}

fn is_false(value: &Expr) -> bool {
    matches!(value, Expr::Constant(constant)
        if matches!(constant.value, ast::Constant::Bool(false)))
}

/// The argument names a `pytest.mark.parametrize` fills from its own table. With
/// `indirect` the fixture of that name still runs.
fn parametrized(decorator: &Expr) -> Vec<String> {
    let Expr::Call(call) = decorator else {
        return Vec::new();
    };
    let named = |wanted: &str| {
        call.keywords
            .iter()
            .find(|keyword| keyword.arg.as_deref() == Some(wanted))
            .map(|keyword| &keyword.value)
    };
    let marks = matches!(call.func.as_ref(), Expr::Attribute(mark)
        if mark.attr.as_str() == "parametrize");
    if !marks || named("indirect").is_some_and(|value| !is_false(value)) {
        return Vec::new();
    }
    let texts = match call.args.first().or_else(|| named("argnames")) {
        Some(Expr::List(names)) => names.elts.iter().collect(),
        Some(Expr::Tuple(names)) => names.elts.iter().collect(),
        Some(names) => vec![names],
        None => Vec::new(),
    };
    texts
        .into_iter()
        .filter_map(|name| match name {
            Expr::Constant(constant) => constant.value.as_str(),
            _ => None,
        })
        .flat_map(|names| names.split(','))
        .map(|name| name.trim().to_string())
        .collect()
}

fn assigned_name(target: &Expr) -> Option<String> {
    match target {
        Expr::Name(name) => Some(name.id.to_string()),
        _ => None,
    }
}

/// What the statement reads, without the names it binds itself.
fn read_definition(definition: &Stmt) -> Definition {
    let mut found = Definition::default();
    let mut bound = BTreeSet::new();
    let whole = std::slice::from_ref(definition);
    visit_exprs_in_statements(whole, &mut |part| match part {
        Expr::Name(name) if matches!(name.ctx, ExprContext::Load) => {
            found.asserts |= asserts(&name.id);
            found.reads.insert(name.id.to_string());
        }
        Expr::Name(name) => {
            bound.insert(name.id.to_string());
        }
        Expr::Attribute(attribute) if matches!(attribute.ctx, ExprContext::Load) => {
            found.asserts |= asserts(&attribute.attr);
            let own = match attribute.value.as_ref() {
                Expr::Name(root) => matches!(root.id.as_str(), "self" | "cls"),
                Expr::Call(call) => {
                    matches!(call.func.as_ref(), Expr::Name(root) if root.id.as_str() == "super")
                }
                _ => false,
            };
            let to = if own {
                &mut found.own
            } else {
                &mut found.reads
            };
            to.insert(attribute.attr.to_string());
        }
        _ => {}
    });
    visit_statements(whole, &mut |stmt| {
        found.asserts |= matches!(stmt, Stmt::Assert(_));
        let (name, args) = match stmt {
            Stmt::FunctionDef(def) => (def.name.as_str(), &def.args),
            Stmt::AsyncFunctionDef(def) => (def.name.as_str(), &def.args),
            _ => return,
        };
        let parameters = args
            .posonlyargs
            .iter()
            .chain(&args.args)
            .chain(&args.kwonlyargs)
            .map(|parameter| parameter.def.arg.to_string());
        if std::ptr::eq(stmt, definition) {
            found.parameters = parameters.collect();
        } else {
            bound.insert(name.to_string());
            bound.extend(parameters);
        }
    });
    if !matches!(definition, Stmt::Assign(_) | Stmt::AnnAssign(_)) {
        found.reads.retain(|name| !bound.contains(name));
    }
    found
}

fn asserts(name: &str) -> bool {
    ["assert", "raises", "fail", "expect", "verify", "check"]
        .iter()
        .any(|word| name.starts_with(word))
}

#[cfg(test)]
mod tests;
