//! What the code a test file runs before a test may replace (#22176).
//!
//! `Stats.record = fake` at module scope, or in a `setUpClass`, replaces the
//! method for every later `Stats(1).record(3)`, and the test body shows no
//! sign of it. This read collects, from the code that runs before the test:
//!
//! - module-level statements and the statements of every class body, which run
//!   at import;
//! - the module's setup hooks, and those of the test's class and of its bases
//!   in the same file;
//! - the fixtures of the file the test runs under: autouse ones and those the
//!   test, a `usefixtures` mark on it, its class or its module, or another
//!   such fixture requests;
//! - the functions and methods of the file any of these call.
//!
//! Writes are read by the rules the test body is read by. A function of
//! another test file is not followed, but it may replace the class it is
//! handed, so a class handed to one counts as replaced
//! ([`Setup::may_write`] says which functions those are).
//!
//! Not read: a function of another file that is not handed the class, a call
//! inside another expression, and what the setup of an unrelated class leaves
//! behind.

mod code_facts;

use self::code_facts::{Call, CodeFacts, is_false};
use super::super::fixture_substitution::{
    ANY_FIXTURE, CLASS_SETUP_HOOKS, MODULE_SETUP_HOOKS, fixture_aliases, fixture_decorator,
    parameter_names, renamed_to, usefixtures_names, usefixtures_names_in_text,
};
use super::super::source_utils::text_for_range;
use super::super::{PythonImport, PythonOwner, PythonTest};
use super::{Replaced, callee_text};
use rustpython_parser::ast::{self, Expr, Ranged, Stmt};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// The names the setup code around a test may replace.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(in super::super) struct SetupReplacements {
    /// By code that runs at import, shared by every test of the module.
    at_import: Arc<Part>,
    /// By the hooks and fixtures around this test.
    around: Part,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Part {
    /// Attribute names it writes or may write.
    replaced: Replaced,
    /// Names, as imported, it hands to a function that may write them.
    handed: BTreeSet<String>,
}

impl SetupReplacements {
    /// Whether the setup may replace `owner`, a method, on its class.
    fn may_replace(&self, owner: &PythonOwner) -> bool {
        let mut names = owner.qualified_name.rsplit('.');
        let method = names.next().unwrap_or_default();
        let class = names.next();
        [self.at_import.as_ref(), &self.around]
            .into_iter()
            .any(|part| {
                part.replaced.may_name(method)
                    || class.is_some_and(|class| part.handed.contains(class))
            })
    }
}

/// Whether code that runs before `test` may replace `owner`, a method.
pub(in super::super) fn setup_replaces_method(test: &PythonTest, owner: &PythonOwner) -> bool {
    test.constant_rebinding
        .setup_replacements
        .may_replace(owner)
}

/// Record on each test what the setup code around it may replace.
pub(in super::super) fn attach_setup_replacements(
    source: &str,
    module: &[Stmt],
    imports: &[PythonImport],
    tests: &mut [PythonTest],
) {
    let setup = Setup::new(source, module, imports);
    let at_import = Arc::new(setup.at_import());
    // Tests of one class with the same fixtures share one answer.
    let mut answers: BTreeMap<(String, BTreeSet<String>), Arc<SetupReplacements>> = BTreeMap::new();
    for test in tests {
        let class = test
            .qualified_name
            .rsplit_once('.')
            .map_or("", |(class, _)| class);
        let mut wanted: BTreeSet<String> = test.fixtures.iter().cloned().collect();
        if test.body_text.contains("getfixturevalue") {
            wanted.insert(ANY_FIXTURE.to_string());
        }
        wanted.extend(
            setup
                .marks
                .get(&test.qualified_name)
                .into_iter()
                .flatten()
                .cloned(),
        );
        wanted.retain(|name| name == ANY_FIXTURE || setup.fixtures.contains_key(name));
        test.constant_rebinding.setup_replacements = answers
            .entry((class.to_string(), wanted))
            .or_insert_with_key(|(class, wanted)| {
                Arc::new(SetupReplacements {
                    at_import: at_import.clone(),
                    around: setup.around(class, wanted),
                })
            })
            .clone();
    }
}

/// A function of the file: a hook, a fixture, a helper or a test.
struct Function<'a> {
    name: &'a str,
    /// `""` at module level, else the dotted class.
    class: String,
    facts: CodeFacts,
    /// Fixtures a fixture requests by its parameters.
    requests: Vec<String>,
    is_fixture: bool,
}

struct Setup<'a> {
    source: &'a str,
    fixture_aliases: Vec<String>,
    has_marks: bool,
    functions: Vec<Function<'a>>,
    by_name: BTreeMap<&'a str, Vec<usize>>,
    /// Setup hooks and autouse fixtures by their class, `""` at module level.
    unrequested: BTreeMap<String, Vec<usize>>,
    fixtures: BTreeMap<String, Vec<usize>>,
    /// Bases each class of the file spells, by its dotted name.
    bases: BTreeMap<String, Vec<String>>,
    /// Fixtures the `usefixtures` marks of the module (`""`), a class or a
    /// test request.
    marks: BTreeMap<String, Vec<String>>,
    /// The module each import of the file, at any depth, binds a name from.
    modules: BTreeMap<String, String>,
    top_level: CodeFacts,
    /// Names bound to other names: imports under an alias and the aliases of
    /// top-level code.
    aliases: BTreeMap<String, Vec<String>>,
}

impl<'a> Setup<'a> {
    fn new(source: &'a str, module: &'a [Stmt], imports: &[PythonImport]) -> Self {
        let mut setup = Self {
            source,
            fixture_aliases: fixture_aliases(imports),
            has_marks: source.contains("usefixtures"),
            functions: Vec::new(),
            by_name: BTreeMap::new(),
            unrequested: BTreeMap::new(),
            fixtures: BTreeMap::new(),
            bases: BTreeMap::new(),
            marks: BTreeMap::new(),
            modules: BTreeMap::new(),
            top_level: CodeFacts::default(),
            aliases: BTreeMap::new(),
        };
        super::super::module_constants::visit_statements(module, &mut |stmt| {
            setup.read_import(stmt);
        });
        setup.read_suite(module, "");
        for (at, function) in setup.functions.iter().enumerate() {
            setup.by_name.entry(function.name).or_default().push(at);
        }
        for (alias, value) in &setup.top_level.aliases {
            setup
                .aliases
                .entry(alias.clone())
                .or_default()
                .push(value.clone());
        }
        setup
    }

    fn read_import(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::Import(import) => {
                for name in &import.names {
                    let module = name.name.to_string();
                    let bound = name.asname.as_ref().map_or_else(
                        || module.split('.').next().unwrap_or_default().to_string(),
                        ToString::to_string,
                    );
                    self.modules.insert(bound, module);
                }
            }
            Stmt::ImportFrom(import) => {
                let relative = import.level.is_some_and(|level| level.to_u32() > 0);
                let module = format!(
                    "{}{}",
                    if relative { "." } else { "" },
                    import.module.as_deref().unwrap_or_default()
                );
                for name in &import.names {
                    let bound = name.asname.as_ref().unwrap_or(&name.name).to_string();
                    if bound != name.name.as_str() {
                        self.aliases
                            .entry(bound.clone())
                            .or_default()
                            .push(name.name.to_string());
                    }
                    self.modules.insert(bound, module.clone());
                }
            }
            _ => {}
        }
    }

    fn read_suite(&mut self, suite: &'a [Stmt], class: &str) {
        let qualified = |name: &str| {
            if class.is_empty() {
                name.to_string()
            } else {
                format!("{class}.{name}")
            }
        };
        for stmt in suite {
            let (name, decorators, args) = match stmt {
                Stmt::FunctionDef(function) => {
                    (&function.name, &function.decorator_list, &function.args)
                }
                Stmt::AsyncFunctionDef(function) => {
                    (&function.name, &function.decorator_list, &function.args)
                }
                Stmt::ClassDef(inner) => {
                    let name = qualified(&inner.name);
                    self.read_mark(&name, &inner.decorator_list);
                    self.bases
                        .entry(name.clone())
                        .or_default()
                        .extend(inner.bases.iter().filter_map(callee_text));
                    self.read_suite(&inner.body, &name);
                    continue;
                }
                Stmt::Import(_) | Stmt::ImportFrom(_) => continue,
                // `if sys.platform == "win32":` around a class or a helper.
                Stmt::If(_) | Stmt::Try(_) => {
                    if let Stmt::If(stmt) = stmt {
                        self.top_level.read_condition(&stmt.test);
                    }
                    for suite in super::compound_suites(stmt).into_iter().flatten() {
                        self.read_suite(suite, class);
                    }
                    continue;
                }
                _ => {
                    self.top_level.read(stmt, false);
                    if self.has_marks {
                        let text = text_for_range(self.source, stmt.range());
                        self.marks
                            .entry(class.to_string())
                            .or_default()
                            .extend(usefixtures_names_in_text(&text));
                    }
                    continue;
                }
            };
            self.read_mark(&qualified(name), decorators);
            self.read_function(stmt, name, class, decorators, args);
        }
    }

    fn read_mark(&mut self, target: &str, decorators: &[Expr]) {
        if self.has_marks {
            self.marks
                .entry(target.to_string())
                .or_default()
                .extend(usefixtures_names(decorators, self.source));
        }
    }

    fn read_function(
        &mut self,
        stmt: &Stmt,
        name: &'a str,
        class: &str,
        decorators: &[Expr],
        args: &ast::Arguments,
    ) {
        let mut facts = CodeFacts::default();
        // `self` or `cls` is the test object, except in a static method.
        let on_test_object = !class.is_empty()
            && !decorators
                .iter()
                .any(|decorator| callee_text(decorator).as_deref() == Some("staticmethod"));
        facts.read(stmt, on_test_object);
        facts.read_parameters(args);
        let at = self.functions.len();
        let fixture = fixture_decorator(decorators, &self.fixture_aliases);
        if let Some(decorator) = fixture {
            let mut autouse = false;
            let mut names = vec![name.to_string()];
            if let Expr::Call(call) = decorator {
                for keyword in &call.keywords {
                    match keyword.arg.as_deref() {
                        Some("name") => names
                            .push(renamed_to(decorator).unwrap_or_else(|| ANY_FIXTURE.to_string())),
                        Some("autouse") => autouse = !is_false(&keyword.value),
                        Some(_) => {}
                        None => autouse = true,
                    }
                }
            }
            for name in names {
                self.fixtures.entry(name).or_default().push(at);
            }
            if autouse {
                self.unrequested
                    .entry(class.to_string())
                    .or_default()
                    .push(at);
            }
        } else if if class.is_empty() {
            MODULE_SETUP_HOOKS.contains(&name)
        } else {
            CLASS_SETUP_HOOKS.contains(&name)
        } {
            self.unrequested
                .entry(class.to_string())
                .or_default()
                .push(at);
        }
        self.functions.push(Function {
            name,
            class: class.to_string(),
            facts,
            requests: if fixture.is_some() {
                parameter_names(args)
            } else {
                Vec::new()
            },
            is_fixture: fixture.is_some(),
        });
    }

    /// `class` and the bases it reaches in this file.
    fn lineage(&self, class: &str) -> BTreeSet<String> {
        let mut seen = BTreeSet::new();
        let mut pending = vec![class.to_string()];
        while let Some(class) = pending.pop() {
            if class.is_empty() || !seen.insert(class.clone()) {
                continue;
            }
            pending.extend(self.bases.get(&class).into_iter().flatten().cloned());
        }
        seen
    }

    fn at_import(&self) -> Part {
        let lineage = BTreeSet::new();
        let mut reached = vec![&self.top_level];
        reached.extend(self.reached_from(self.called(&self.top_level, &lineage), &[], &lineage));
        self.answer(&reached, &lineage)
    }

    fn around(&self, class: &str, wanted: &BTreeSet<String>) -> Part {
        let lineage = self.lineage(class);
        let scopes = || std::iter::once("").chain(lineage.iter().map(String::as_str));
        let run: Vec<usize> = scopes()
            .filter_map(|scope| self.unrequested.get(scope))
            .flatten()
            .copied()
            .collect();
        let requested: Vec<&str> = scopes()
            .filter_map(|scope| self.marks.get(scope))
            .flatten()
            .chain(wanted)
            .map(String::as_str)
            .collect();
        let reached = self.reached_from(run, &requested, &lineage);
        self.answer(&reached, &lineage)
    }

    /// The code of `run` and of the fixtures `requested`, with all it calls
    /// and requests in this file.
    fn reached_from<'s>(
        &'s self,
        run: Vec<usize>,
        requested: &[&'s str],
        lineage: &BTreeSet<String>,
    ) -> Vec<&'s CodeFacts> {
        let mut pending = run;
        let mut asked: BTreeSet<&str> = BTreeSet::new();
        let mut requests: Vec<&str> = requested.to_vec();
        let mut taken: BTreeSet<usize> = BTreeSet::new();
        let mut reached = Vec::new();
        loop {
            while let Some(name) = requests.pop() {
                if !asked.insert(name) {
                    continue;
                }
                // A fixture whose public name is unreadable answers to all.
                let answering: Vec<usize> = if name == ANY_FIXTURE {
                    self.fixtures.values().flatten().copied().collect()
                } else {
                    [name, ANY_FIXTURE]
                        .into_iter()
                        .filter_map(|name| self.fixtures.get(name))
                        .flatten()
                        .copied()
                        .collect()
                };
                pending.extend(answering.into_iter().filter(|at| {
                    self.functions.get(*at).is_some_and(|function| {
                        function.class.is_empty() || lineage.contains(&function.class)
                    })
                }));
            }
            let Some(at) = pending.pop() else {
                return reached;
            };
            let Some(function) = self.functions.get(at) else {
                continue;
            };
            if !taken.insert(at) {
                continue;
            }
            requests.extend(
                function
                    .requests
                    .iter()
                    .chain(&function.facts.requests)
                    .map(String::as_str),
            );
            reached.push(&function.facts);
            pending.extend(self.called(&function.facts, lineage));
        }
    }

    /// The functions of this file `facts` calls.
    fn called(&self, facts: &CodeFacts, lineage: &BTreeSet<String>) -> Vec<usize> {
        facts
            .calls
            .iter()
            .flat_map(|call| self.runs(call, lineage))
            .collect()
    }

    /// The functions of this file `call` may run. A method called on an
    /// object ripr cannot type may be any method of that name.
    fn runs(&self, call: &Call, lineage: &BTreeSet<String>) -> Vec<usize> {
        let named = |name: &str| self.by_name.get(name).into_iter().flatten().copied();
        let class_of = |at: usize| self.functions.get(at).map(|function| &*function.class);
        let Some((receiver, method)) = call.callee.rsplit_once('.') else {
            if self.bases.contains_key(&call.callee) {
                return named("__init__")
                    .filter(|at| class_of(*at) == Some(&call.callee))
                    .collect();
            }
            return named(&call.callee)
                .filter(|at| {
                    self.functions
                        .get(*at)
                        .is_some_and(|function| function.class.is_empty() && !function.is_fixture)
                })
                .collect();
        };
        let root = receiver.split('.').next().unwrap_or(receiver);
        named(method)
            .filter(|at| {
                class_of(*at).is_some_and(|class| {
                    !class.is_empty()
                        && if matches!(receiver, "self" | "cls" | "super") {
                            lineage.contains(class)
                        } else if self.bases.contains_key(receiver) {
                            class == receiver
                        } else {
                            !self.modules.contains_key(root)
                        }
                })
            })
            .collect()
    }

    /// Whether `call` runs a function of another test file, which may replace
    /// what it is handed: one imported from a module that is neither a known
    /// library nor, by name, the production package a handed name comes from,
    /// or a method the test's class inherits from such a module.
    fn may_write(&self, call: &Call, lineage: &BTreeSet<String>) -> bool {
        if call.handed.is_empty() || !self.runs(call, lineage).is_empty() {
            return false;
        }
        let root = call.callee.split('.').next().unwrap_or(&call.callee);
        if matches!(root, "self" | "cls" | "super") {
            return call.callee.matches('.').count() == 1
                && lineage.iter().any(|class| {
                    self.bases.get(class).into_iter().flatten().any(|base| {
                        let root = base.split('.').next().unwrap_or(base);
                        self.modules
                            .get(root)
                            .is_some_and(|module| !is_library(module))
                    })
                });
        }
        let Some(module) = self.modules.get(root) else {
            return false;
        };
        let package = |module: &str| module.split('.').next().unwrap_or_default().to_string();
        let production = !module.starts_with('.')
            && !module
                .split('.')
                .any(|segment| segment.to_ascii_lowercase().contains("test"))
            && call.handed.iter().any(|name| {
                self.modules
                    .get(name)
                    .is_some_and(|from| package(from) == package(module))
            });
        !is_library(module) && !production
    }

    fn answer(&self, reached: &[&CodeFacts], lineage: &BTreeSet<String>) -> Part {
        let mut answer = Part::default();
        // A followed helper that hands its own parameter on: what its callers
        // hand it may be replaced too.
        let hands_on = reached.iter().any(|facts| {
            let own = facts.names_of_parameters();
            !own.is_empty()
                && facts.calls.iter().any(|call| {
                    call.handed.iter().any(|name| own.contains(name.as_str()))
                        && self.may_write(call, lineage)
                })
        });
        let mut aliases: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for facts in reached {
            answer.replaced.merge(&facts.replaced);
            for (alias, value) in &facts.aliases {
                aliases.entry(alias).or_default().push(value);
            }
            for call in &facts.calls {
                if self.may_write(call, lineage)
                    || (hands_on && !self.runs(call, lineage).is_empty())
                {
                    answer.handed.extend(call.handed.iter().cloned());
                }
            }
        }
        // `target = Stats` before `install(target)`, and imports under
        // another name.
        let mut pending: Vec<String> = answer.handed.iter().cloned().collect();
        while let Some(name) = pending.pop() {
            let values = aliases
                .get(name.as_str())
                .into_iter()
                .flatten()
                .copied()
                .chain(
                    self.aliases
                        .get(&name)
                        .into_iter()
                        .flatten()
                        .map(String::as_str),
                );
            for value in values {
                if answer.handed.insert(value.to_string()) {
                    pending.push(value.to_string());
                }
            }
        }
        answer
    }
}

/// The first segments of modules whose functions read, wrap or register a
/// class and do not replace its methods. An unknown one is a test file's.
const LIBRARIES: &[&str] = &[
    "abc",
    "ast",
    "asyncio",
    "attr",
    "attrs",
    "builtins",
    "click",
    "collections",
    "concurrent",
    "contextlib",
    "copy",
    "copyreg",
    "ctypes",
    "dataclasses",
    "datetime",
    "decimal",
    "django",
    "enum",
    "factory",
    "faker",
    "fastapi",
    "flask",
    "fractions",
    "functools",
    "gc",
    "hypothesis",
    "importlib",
    "inspect",
    "io",
    "itertools",
    "json",
    "logging",
    "marshmallow",
    "math",
    "mixer",
    "mock",
    "model_bakery",
    "multiprocessing",
    "numpy",
    "operator",
    "os",
    "pandas",
    "parameterized",
    "pathlib",
    "pickle",
    "pkgutil",
    "platform",
    "pprint",
    "pydantic",
    "pydoc",
    "pytest",
    "pytest_asyncio",
    "random",
    "re",
    "rest_framework",
    "six",
    "sqlalchemy",
    "starlette",
    "string",
    "subprocess",
    "sys",
    "tempfile",
    "textwrap",
    "threading",
    "time",
    "traceback",
    "trio",
    "types",
    "typing",
    "typing_extensions",
    "unittest",
    "uuid",
    "warnings",
    "weakref",
];

fn is_library(module: &str) -> bool {
    LIBRARIES.contains(&module.split('.').next().unwrap_or(module))
}

#[cfg(test)]
mod tests;
