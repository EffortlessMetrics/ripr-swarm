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
use std::collections::{BTreeMap, HashSet};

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
    for owner in owners.iter_mut().filter(|owner| asked(owner)) {
        let Some(files) = mentions.get(owner.name.as_str()) else {
            continue;
        };
        owner.test_file_reach = test_file_reach(owner, files, sources, tests, &modules);
    }
}

/// The first test file, by path, of `files` that may run `owner` this way.
fn test_file_reach(
    owner: &PythonOwner,
    files: &BTreeSet<&Path>,
    sources: &HashMap<PathBuf, String>,
    tests: &[PythonTest],
    modules: &Modules<'_>,
) -> Option<TestFileReach> {
    for file in files.iter().copied().filter(|file| *file != owner.file) {
        let Some(source) = sources.get(file) else {
            continue;
        };
        if replaces(source, &owner.name) {
            continue;
        }
        let Ok(parsed) = parse_module_shared(file, source) else {
            continue;
        };
        let Mod::Module(module) = parsed.as_ref() else {
            continue;
        };
        let Some(aliases) = names_given(file, &module.body, owner, modules) else {
            continue;
        };
        let locals: BTreeSet<String> = aliases
            .into_iter()
            .chain(std::iter::once(owner.name.clone()))
            .collect();
        let names = FileNames::of(&module.body, &locals);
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
        if let Some(found) = imported_reach(file, &helpers, sources, tests, modules) {
            return Some(found);
        }
    }
    None
}

/// A test file that uses one of `helpers`, functions of the module `from`.
fn imported_reach(
    from: &Path,
    helpers: &BTreeSet<String>,
    sources: &HashMap<PathBuf, String>,
    tests: &[PythonTest],
    modules: &Modules<'_>,
) -> Option<TestFileReach> {
    let mut using: Vec<(&PathBuf, &String)> = sources
        .iter()
        .filter(|(file, source)| {
            file.as_path() != from
                && is_test_file(file)
                && helpers.iter().any(|name| mentions_word(source, name))
        })
        .collect();
    using.sort();
    let is_it = |module: &str| {
        let module = module.trim_start_matches('.');
        !module.is_empty() && modules.named(module).any(|(file, _)| file == from)
    };
    for (file, source) in using {
        let Ok(parsed) = parse_module_shared(file, source) else {
            continue;
        };
        let Mod::Module(module) = parsed.as_ref() else {
            continue;
        };
        let mut locals = BTreeSet::new();
        visit_statements(&module.body, &mut |stmt| match stmt {
            Stmt::Import(import) if import.names.iter().any(|alias| is_it(&alias.name)) => {
                locals.extend(helpers.iter().cloned());
            }
            Stmt::ImportFrom(import) => {
                let source_module = import_source_module(file, import);
                let whole = is_it(&source_module);
                for alias in &import.names {
                    let imported = alias.name.as_str();
                    if whole && helpers.contains(imported) {
                        let given = alias.asname.as_ref().unwrap_or(&alias.name);
                        locals.insert(given.to_string());
                    } else if whole && imported == "*"
                        || is_it(&format!("{source_module}.{imported}"))
                    {
                        locals.extend(helpers.iter().cloned());
                    }
                }
            }
            _ => {}
        });
        if locals.is_empty() || locals.iter().any(|name| replaces(source, name)) {
            continue;
        }
        let names = FileNames::of(&module.body, &locals);
        let direct = names.used_directly(file, tests, &locals);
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
    /// Whether it reads the changed function or leads to code that does.
    leads: bool,
}

/// `None` for the class of a top-level definition.
type Key = (Option<String>, String);

struct FileNames {
    definitions: BTreeMap<Key, Definition>,
    bases: BTreeMap<String, Vec<String>>,
}

impl FileNames {
    /// The definitions of the file, those marked that lead to one of `locals`.
    fn of(body: &[Stmt], locals: &BTreeSet<String>) -> Self {
        let mut names = Self {
            definitions: BTreeMap::new(),
            bases: BTreeMap::new(),
        };
        for stmt in body {
            names.define(None, stmt);
            if let Stmt::ClassDef(class) = stmt {
                let bases = class.bases.iter().filter_map(|base| match base {
                    Expr::Name(base) => Some(base.id.to_string()),
                    _ => None,
                });
                names.bases.insert(class.name.to_string(), bases.collect());
                for stmt in &class.body {
                    names.define(Some(class.name.as_str()), stmt);
                }
            }
        }
        for definition in names.definitions.values_mut() {
            definition.leads = !definition.reads.is_disjoint(locals);
        }
        loop {
            let leading: Vec<Key> = names
                .definitions
                .iter()
                .filter(|((class, _), definition)| {
                    !definition.leads && names.next(class.as_deref(), definition).is_some()
                })
                .map(|(key, _)| key.clone())
                .collect();
            if leading.is_empty() {
                return names;
            }
            for key in leading {
                if let Some(definition) = names.definitions.get_mut(&key) {
                    definition.leads = true;
                }
            }
        }
    }

    fn define(&mut self, class: Option<&str>, stmt: &Stmt) {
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
                    && keywords
                        .iter()
                        .any(|keyword| keyword.arg.as_deref() == Some("autouse"));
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

    /// The definition that `reader`, of `class`, uses and that leads to the
    /// changed function.
    fn next(&self, class: Option<&str>, reader: &Definition) -> Option<&Key> {
        self.definitions
            .iter()
            .filter(|(_, definition)| definition.leads)
            .map(|(key, _)| key)
            .find(|(of, name)| match of {
                None => reader.reads.contains(name),
                Some(of) => {
                    // `Client().run(1)`, or a class made only to be entered.
                    let made = reader.reads.contains(of)
                        && (reader.reads.contains(name) || name.starts_with("__"));
                    let own = reader.own.contains(name);
                    made || own && class.is_some_and(|class| self.related(class, of))
                }
            })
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

    fn leading_top_level(&self) -> BTreeSet<String> {
        self.definitions
            .iter()
            .filter(|((class, _), definition)| class.is_none() && definition.leads)
            .map(|((_, name), _)| name.clone())
            .collect()
    }

    /// The name through which a test of the file may run the function. A test
    /// that names the function itself is the other relations' to judge.
    fn used_by_a_test(&self, file: &Path, tests: &[PythonTest]) -> Option<String> {
        self.running(file, tests).find_map(|(test, class, reader)| {
            let key = self.next(class, reader).or_else(|| self.hook(class))?;
            (!test.assertions.is_empty() || reader.asserts || self.asserting(key))
                .then(|| key.1.clone())
        })
    }

    /// The one of `locals` that a test of the file reads itself.
    fn used_directly(
        &self,
        file: &Path,
        tests: &[PythonTest],
        locals: &BTreeSet<String>,
    ) -> Option<String> {
        self.running(file, tests)
            .find_map(|(_, _, reader)| reader.reads.intersection(locals).next().cloned())
    }

    /// The tests of the file that run, each with its class and definition.
    fn running<'n>(
        &'n self,
        file: &'n Path,
        tests: &'n [PythonTest],
    ) -> impl Iterator<Item = (&'n PythonTest, Option<&'n str>, &'n Definition)> {
        tests
            .iter()
            .filter(move |test| test.file == file && never_runs(test).is_none())
            .filter_map(|test| {
                let class = test.qualified_name.rsplit_once('.').map(|(class, _)| class);
                let key = (class.map(str::to_string), test.name.clone());
                Some((test, class, self.definitions.get(&key)?))
            })
    }

    /// Code the framework runs around a test of `class` that leads there.
    fn hook(&self, class: Option<&str>) -> Option<&Key> {
        self.definitions
            .iter()
            .filter(|(_, definition)| definition.leads)
            .find(|((of, name), definition)| match of {
                None => definition.automatic || FILE_HOOKS.contains(&name.as_str()),
                Some(of) => {
                    (definition.automatic || CLASS_HOOKS.contains(&name.as_str()))
                        && class.is_some_and(|class| self.inherits(class, of))
                }
            })
            .map(|(key, _)| key)
    }

    /// Whether the definition at `key` or one it leads through asserts.
    fn asserting(&self, key: &Key) -> bool {
        let mut at = Some(key);
        let mut seen = BTreeSet::new();
        while let Some(key) = at {
            let Some(definition) = self.definitions.get(key) else {
                return false;
            };
            if definition.asserts {
                return true;
            }
            if !seen.insert(key) {
                return false;
            }
            at = self.next(key.0.as_deref(), definition);
        }
        false
    }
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
