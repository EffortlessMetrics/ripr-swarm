//! What the code of a test file outside its tests may replace (#22176).
//!
//! `Stats.record = fake` at module scope, or in a `setUpClass`, replaces the
//! method for every later `Stats(1).record(3)`, and the test body shows no
//! sign of it. Which hooks, fixtures, helpers and context managers run before
//! a test is not traced: following them left a hole for every way one can
//! reach another. A write anywhere outside the tests counts for each test of
//! the file, except in a fixture or a helper that nothing in the file names, or
//! only other tests do.
//!
//! Writes are read by the rules the test body is read by. A function of
//! another test file is not read, but it may replace the class it is handed,
//! so a class handed to one counts as replaced.
//!
//! Not read: a function of another file that is not handed the class, and what
//! other tests of the file leave behind.

mod code_facts;

use self::code_facts::{CodeFacts, Modules, is_false};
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
    /// By the test's own decorators, and the fixtures and helpers that only
    /// tests name.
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
    /// Whether the setup may replace `owner`, a method, on its class. For a
    /// function nested in a method, replacing that method counts too.
    fn may_replace(&self, owner: &PythonOwner) -> bool {
        let names: Vec<&str> = owner.qualified_name.split('.').collect();
        let written = names
            .iter()
            .skip(1)
            .chain(names.first().filter(|_| names.len() == 1));
        let holders = names.iter().rev().skip(1);
        [self.shared.as_ref(), &self.own].into_iter().any(|part| {
            written.clone().any(|name| part.replaced.may_name(name))
                || holders.clone().any(|name| part.handed.contains(*name))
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
        defined: BTreeSet::new(),
        shared: CodeFacts::default(),
        on_request: Vec::new(),
        own: BTreeMap::new(),
    };
    super::super::module_constants::visit_statements(module, &mut |stmt| {
        outside.read_name(stmt);
    });
    outside.read_suite(module, "");
    outside.attach(tests);
}

/// A fixture or a module-level helper, which runs only where it is named.
struct OnRequest {
    /// The names it answers to.
    names: Vec<String>,
    facts: CodeFacts,
}

struct Outside<'a> {
    source: &'a str,
    fixture_aliases: Vec<String>,
    test_names: BTreeSet<String>,
    /// The modules the imports of the file, at any depth, bind a name from.
    modules: Modules,
    /// The functions, classes and assigned attributes of the file, at any
    /// depth: what `object.name(...)` may run.
    defined: BTreeSet<String>,
    shared: CodeFacts,
    /// Fixtures and helpers that run only where they are named.
    on_request: Vec<OnRequest>,
    /// The decorators of each test, with their text.
    own: BTreeMap<String, (CodeFacts, String)>,
}

impl Outside<'_> {
    fn read_name(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::FunctionDef(function) => {
                self.defined.insert(function.name.to_string());
            }
            Stmt::AsyncFunctionDef(function) => {
                self.defined.insert(function.name.to_string());
            }
            Stmt::ClassDef(class) => {
                self.defined.insert(class.name.to_string());
                self.read_class_attributes(&class.body);
            }
            // `self.prepare = helper`.
            Stmt::Assign(assign) => {
                for target in &assign.targets {
                    if let Expr::Attribute(attribute) = target {
                        self.defined.insert(attribute.attr.to_string());
                    }
                }
            }
            Stmt::Import(import) => {
                for name in &import.names {
                    let module = name.name.to_string();
                    let bound = name.asname.as_ref().map_or_else(
                        || module.split('.').next().unwrap_or_default().to_string(),
                        ToString::to_string,
                    );
                    self.modules.entry(bound).or_default().insert(module);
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
                        .entry(bound)
                        .or_default()
                        .insert(format!("{module}.{}", name.name));
                }
            }
            _ => {}
        }
    }

    /// `prepare = staticmethod(helper)` in a class body, under an `if` too.
    fn read_class_attributes(&mut self, body: &[Stmt]) {
        for stmt in body {
            if let Stmt::Assign(assign) = stmt {
                for target in &assign.targets {
                    if let Expr::Name(name) = target {
                        self.defined.insert(name.id.to_string());
                    }
                }
            }
            for suite in super::compound_suites(stmt).into_iter().flatten() {
                self.read_class_attributes(suite);
            }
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
        let fixture = fixture_decorator(decorators, &self.fixture_aliases);
        // A fixture can be named like a test (`test_client`), and a test under
        // an `if` is not on the list.
        if fixture.is_none() && (self.test_names.contains(qualified) || name.starts_with("test")) {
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
        // The runner calls a hook, and a decorator may call what it wraps. A
        // `teardown_module` runs after the tests.
        let is_helper = !is_member
            && decorators.is_empty()
            && !name.starts_with("pytest_")
            && !name.to_ascii_lowercase().starts_with("setup");
        let names = match fixture {
            Some(decorator) => requested_names(name, decorator),
            None => is_helper.then(|| vec![name.to_string()]),
        };
        match names {
            Some(names) => self.on_request.push(OnRequest { names, facts }),
            None => self.shared.merge(facts),
        }
    }

    fn attach(mut self, tests: &mut [PythonTest]) {
        // One that code outside the tests names (another fixture's parameter,
        // a call, a `usefixtures` mark of a class) may run for any test.
        let mut waiting: Vec<Option<OnRequest>> = self.on_request.drain(..).map(Some).collect();
        let mut by_name: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (at, code) in waiting.iter().enumerate() {
            for name in code.iter().flat_map(|code| &code.names) {
                by_name.entry(name.clone()).or_default().push(at);
            }
        }
        let mut words: Vec<String> = self.shared.words.iter().cloned().collect();
        while let Some(word) = words.pop() {
            for at in by_name.remove(&word).into_iter().flatten() {
                if let Some(code) = waiting.get_mut(at).and_then(Option::take) {
                    words.extend(code.facts.words.iter().cloned());
                    self.shared.merge(code.facts);
                }
            }
        }
        self.on_request = waiting.into_iter().flatten().collect();
        let hands_on = std::iter::once(&self.shared)
            .chain(self.on_request.iter().map(|fixture| &fixture.facts))
            .any(|facts| facts.hands_parameters_on(&self.modules, &self.shared));
        let shared = Arc::new(self.answer(&[&self.shared], hands_on));
        let every_request = {
            let facts: Vec<&CodeFacts> = self
                .on_request
                .iter()
                .map(|fixture| &fixture.facts)
                .collect();
            self.answer(&facts, hands_on)
        };
        let mut by_name: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (at, fixture) in self.on_request.iter().enumerate() {
            for name in &fixture.names {
                by_name.entry(name).or_default().push(at);
            }
        }
        for test in tests {
            let mut facts: Vec<&CodeFacts> = Vec::new();
            let mut names: Vec<&str> = test.fixtures.iter().map(String::as_str).collect();
            if let Some((own, text)) = self.own.get(&test.qualified_name) {
                facts.push(own);
                names.extend(identifiers(text));
            }
            names.extend(identifiers(&test.body_text));
            let mut taken: BTreeSet<usize> = BTreeSet::new();
            while let Some(name) = names.pop() {
                for at in by_name.get(name).into_iter().flatten() {
                    if let Some(fixture) = self.on_request.get(*at)
                        && taken.insert(*at)
                    {
                        names.extend(fixture.facts.words.iter().map(String::as_str));
                        facts.push(&fixture.facts);
                    }
                }
            }
            let mut own = self.answer(&facts, hands_on);
            if test.body_text.contains("getfixturevalue") {
                own.replaced.merge(&every_request.replaced);
                own.handed.extend(every_request.handed.iter().cloned());
            }
            test.constant_rebinding.setup_replacements = Arc::new(SetupReplacements {
                shared: shared.clone(),
                own,
            });
        }
    }

    /// What `code` may replace. With `hands_on`, some helper of the file hands
    /// its own parameter to a function that may write it, so each call of a
    /// function of the file may.
    fn answer(&self, code: &[&CodeFacts], hands_on: bool) -> Part {
        let mut answer = Part::default();
        for facts in code {
            answer.replaced.merge(&facts.replaced);
            for call in &facts.calls {
                if (hands_on && call.may_run_this_file(&self.modules, &self.defined))
                    || facts.may_write(call, &self.modules, &self.shared)
                {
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

fn identifiers(text: &str) -> impl Iterator<Item = &str> {
    text.split(|ch: char| !is_python_identifier_char(ch))
        .filter(|word| !word.is_empty())
}

#[cfg(test)]
mod tests;
