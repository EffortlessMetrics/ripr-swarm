//! What the code of a test file outside its tests may replace (#22176).
//!
//! `Stats.record = fake` at module scope, or in a `setUpClass`, replaces the
//! method for every later `Stats(1).record(3)`, and the test body shows no
//! sign of it. Which hooks, fixtures, helpers and context managers run before
//! a test is not traced: following them left a hole for every way one can
//! reach another. A write anywhere outside the tests counts for each test of
//! the file, except in a fixture that only other tests name.
//!
//! Writes are read by the rules the test body is read by. A function of
//! another test file is not read, but it may replace the class it is handed,
//! so a class handed to one counts as replaced.
//!
//! Not read: a function of another file that is not handed the class, and what
//! other tests of the file leave behind.

mod code_facts;

use self::code_facts::{CodeFacts, is_false};
use super::super::fixture_substitution::{
    ANY_FIXTURE, fixture_aliases, fixture_decorator, renamed_to,
};
use super::super::source_utils::text_for_range;
use super::super::{PythonImport, PythonOwner, PythonTest};
use super::{Replaced, callee_text, is_python_identifier_char};
use rustpython_parser::ast::{self, Expr, Ranged, Stmt};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// The names the code around a test may replace.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(in super::super) struct SetupReplacements {
    /// By code that counts for every test of the module.
    shared: Arc<Part>,
    /// By the test's own decorators and the fixtures only tests name.
    own: Part,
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
        [self.shared.as_ref(), &self.own].into_iter().any(|part| {
            part.replaced.may_name(method) || class.is_some_and(|class| part.handed.contains(class))
        })
    }
}

/// Whether code outside the tests may replace `owner`, a method, for `test`.
pub(in super::super) fn setup_replaces_method(test: &PythonTest, owner: &PythonOwner) -> bool {
    test.constant_rebinding
        .setup_replacements
        .may_replace(owner)
}

/// Record on each test what the code around it may replace.
pub(in super::super) fn attach_setup_replacements(
    source: &str,
    module: &[Stmt],
    imports: &[PythonImport],
    tests: &mut [PythonTest],
) {
    let test_names = tests
        .iter()
        .map(|test| test.qualified_name.clone())
        .collect();
    let mut outside = Outside {
        source,
        fixture_aliases: fixture_aliases(imports),
        test_names,
        modules: BTreeMap::new(),
        shared: CodeFacts::default(),
        fixtures: Vec::new(),
        own: BTreeMap::new(),
    };
    super::super::module_constants::visit_statements(module, &mut |stmt| {
        outside.read_import(stmt);
    });
    outside.read_suite(module, "");
    outside.attach(tests);
}

struct Fixture {
    /// The names it answers to.
    names: Vec<String>,
    facts: CodeFacts,
}

struct Outside<'a> {
    source: &'a str,
    fixture_aliases: Vec<String>,
    test_names: BTreeSet<String>,
    /// The module each import of the file, at any depth, binds a name from.
    modules: BTreeMap<String, String>,
    shared: CodeFacts,
    /// Fixtures that run only when asked for by name.
    fixtures: Vec<Fixture>,
    /// The decorators of each test, with their text.
    own: BTreeMap<String, (CodeFacts, String)>,
}

impl Outside<'_> {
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
                        self.shared.bind_name(&bound, name.name.to_string());
                    }
                    // `from tests import helpers` binds a module.
                    self.modules
                        .insert(bound, format!("{module}.{}", name.name));
                }
            }
            _ => {}
        }
    }

    fn read_suite(&mut self, suite: &[Stmt], class: &str) {
        let qualified = |name: &str| {
            if class.is_empty() {
                name.to_string()
            } else {
                format!("{class}.{name}")
            }
        };
        for stmt in suite {
            match stmt {
                Stmt::FunctionDef(function) => self.read_function(
                    stmt,
                    &function.name,
                    &qualified(&function.name),
                    &function.decorator_list,
                    &function.args,
                    !class.is_empty(),
                ),
                Stmt::AsyncFunctionDef(function) => self.read_function(
                    stmt,
                    &function.name,
                    &qualified(&function.name),
                    &function.decorator_list,
                    &function.args,
                    !class.is_empty(),
                ),
                Stmt::ClassDef(inner) => {
                    self.shared.read_header(stmt);
                    self.read_suite(&inner.body, &qualified(&inner.name));
                }
                Stmt::Import(_) | Stmt::ImportFrom(_) => {}
                // A compound statement can hold tests and fixtures.
                _ => match super::compound_suites(stmt) {
                    Some(suites) => {
                        self.shared.read_header(stmt);
                        for suite in suites {
                            self.read_suite(suite, class);
                        }
                    }
                    None => self.shared.read(stmt, None),
                },
            }
        }
    }

    fn read_function(
        &mut self,
        stmt: &Stmt,
        name: &str,
        qualified: &str,
        decorators: &[Expr],
        args: &ast::Arguments,
        is_member: bool,
    ) {
        if self.test_names.contains(qualified) {
            let (facts, text) = self.own.entry(qualified.to_string()).or_default();
            for decorator in decorators {
                facts.read_decorator(decorator);
                text.push_str(&text_for_range(self.source, decorator.range()));
                text.push(' ');
            }
            return;
        }
        let is_static = decorators
            .iter()
            .any(|decorator| callee_text(decorator).as_deref() == Some("staticmethod"));
        let receiver = args
            .posonlyargs
            .iter()
            .chain(&args.args)
            .next()
            .filter(|_| is_member && !is_static)
            .map(|arg| arg.def.arg.as_str());
        let mut facts = CodeFacts::default();
        facts.read_parameters(args);
        facts.read(stmt, receiver);
        match fixture_decorator(decorators, &self.fixture_aliases)
            .and_then(|decorator| requested_names(name, decorator))
        {
            Some(names) => self.fixtures.push(Fixture { names, facts }),
            None => self.shared.merge(facts),
        }
    }

    fn attach(mut self, tests: &mut [PythonTest]) {
        // A fixture that code outside the tests names (another fixture's
        // parameter, a `usefixtures` mark of a class or of the module) may run
        // for any test.
        loop {
            let (named, unnamed): (Vec<Fixture>, Vec<Fixture>) =
                self.fixtures.drain(..).partition(|fixture| {
                    fixture
                        .names
                        .iter()
                        .any(|name| self.shared.words.contains(name))
                });
            self.fixtures = unnamed;
            if named.is_empty() {
                break;
            }
            for fixture in named {
                self.shared.merge(fixture.facts);
            }
        }
        let hands_on = std::iter::once(&self.shared)
            .chain(self.fixtures.iter().map(|fixture| &fixture.facts))
            .any(|facts| facts.hands_parameters_on(&self.modules));
        let shared = Arc::new(self.answer(&[&self.shared], hands_on));
        let mut by_name: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (at, fixture) in self.fixtures.iter().enumerate() {
            for name in &fixture.names {
                by_name.entry(name).or_default().push(at);
            }
        }
        for test in tests {
            let mut facts: Vec<&CodeFacts> = Vec::new();
            let mut names: Vec<&str> = test.fixtures.iter().map(String::as_str).collect();
            if let Some((own, text)) = self.own.get(&test.qualified_name) {
                facts.push(own);
                names.extend(text.split(|ch: char| !is_python_identifier_char(ch)));
            }
            let asks = test.body_text.contains("getfixturevalue");
            let mut taken: BTreeSet<usize> = BTreeSet::new();
            while let Some(name) = names.pop() {
                for at in by_name.get(name).into_iter().flatten() {
                    if let Some(fixture) = self.fixtures.get(*at)
                        && taken.insert(*at)
                    {
                        names.extend(fixture.facts.words.iter().map(String::as_str));
                        facts.push(&fixture.facts);
                    }
                }
            }
            if asks {
                facts.extend(self.fixtures.iter().map(|fixture| &fixture.facts));
            }
            test.constant_rebinding.setup_replacements = Arc::new(SetupReplacements {
                shared: shared.clone(),
                own: self.answer(&facts, hands_on),
            });
        }
    }

    /// What `code` may replace. With `hands_on`, some helper of the file hands
    /// its own parameter to a function that may write it, so each call may.
    fn answer(&self, code: &[&CodeFacts], hands_on: bool) -> Part {
        let mut answer = Part::default();
        for facts in code {
            answer.replaced.merge(&facts.replaced);
            for call in &facts.calls {
                if hands_on || facts.may_write(call, &self.modules) {
                    answer.handed.extend(call.handed.iter().cloned());
                }
            }
        }
        // `target = Stats` before `install(target)`, and imports under
        // another name.
        let mut pending: Vec<String> = answer.handed.iter().cloned().collect();
        while let Some(name) = pending.pop() {
            for value in code
                .iter()
                .copied()
                .chain(std::iter::once(&self.shared))
                .filter_map(|facts| facts.aliases.get(&name))
                .flatten()
            {
                if answer.handed.insert(value.clone()) {
                    pending.push(value.clone());
                }
            }
        }
        answer
    }
}

/// The names a test asks for the fixture by, or `None` when it can run without
/// being asked for by a name ripr can read.
fn requested_names(name: &str, decorator: &Expr) -> Option<Vec<String>> {
    let mut names = vec![name.to_string()];
    if let Expr::Call(call) = decorator {
        for keyword in &call.keywords {
            match keyword.arg.as_deref()? {
                "name" => names.push(renamed_to(decorator).filter(|name| name != ANY_FIXTURE)?),
                "autouse" if !is_false(&keyword.value) => return None,
                _ => {}
            }
        }
    }
    Some(names)
}

#[cfg(test)]
mod tests;
