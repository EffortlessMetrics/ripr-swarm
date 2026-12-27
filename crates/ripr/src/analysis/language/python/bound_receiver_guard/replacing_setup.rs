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
//!   test, a `usefixtures` mark or another such fixture requests;
//! - the same-file functions and same-class methods any of these call.
//!
//! Writes are read by the rules the test body is read by. A setup statement
//! that only calls a function of another file is not followed. It may replace
//! what it is handed, so the class it receives (bare, or named in a string)
//! and the names it spells in keywords and strings count as replaced.
//!
//! Not read: a function of another file that is handed neither the class nor
//! its name, a call inside another expression, a constructor
//! (`client = Client(Stats)`), and what the setup of an unrelated class leaves
//! behind.

use super::super::fixture_substitution::{
    ANY_FIXTURE, CLASS_SETUP_HOOKS, MODULE_SETUP_HOOKS, fixture_aliases, fixture_decorator,
    parameter_names, renamed_to, usefixtures_names_in_text,
};
use super::super::module_constants::{visit_exprs_in_statements, visit_statements};
use super::super::{PythonImport, PythonOwner, PythonTest};
use super::{Replaced, callee_text};
use rustpython_parser::ast::{self, Constant, Expr, Stmt};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// The names the setup code around a test may replace.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(in super::super) struct SetupReplacements {
    /// Attribute names it writes or may write.
    replaced: Replaced,
    /// Names, as imported, it hands to a function of another file.
    handed: BTreeSet<String>,
}

impl SetupReplacements {
    /// Whether the setup may replace `owner`, a method, on its class.
    fn may_replace(&self, owner: &PythonOwner) -> bool {
        let mut names = owner.qualified_name.rsplit('.');
        let method = names.next().unwrap_or_default();
        self.replaced.may_name(method)
            || names
                .next()
                .is_some_and(|class| self.handed.contains(class))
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
    // Tests of one class with the same fixtures share one answer, so the cost
    // grows with the classes of a file and not with its tests.
    let mut answers: BTreeMap<(String, Vec<String>), Arc<SetupReplacements>> = BTreeMap::new();
    for test in tests {
        let class = test
            .qualified_name
            .rsplit_once('.')
            .map_or("", |(class, _)| class);
        let mut wanted: Vec<String> = test
            .fixtures
            .iter()
            .filter(|name| setup.fixture_names.contains(name.as_str()))
            .cloned()
            .collect();
        if !setup.fixture_names.is_empty() && test.body_text.contains("getfixturevalue") {
            wanted.push(ANY_FIXTURE.to_string());
        }
        wanted.sort();
        test.constant_rebinding.setup_replacements = answers
            .entry((class.to_string(), wanted))
            .or_insert_with_key(|(class, wanted)| Arc::new(setup.around(class, wanted)))
            .clone();
    }
}

/// A function of the file: a hook, a fixture or a helper.
struct Function<'a> {
    name: &'a str,
    /// `""` at module level, else the dotted class.
    class: String,
    facts: CodeFacts,
    fixture: Option<Fixture>,
}

struct Fixture {
    names: Vec<String>,
    autouse: bool,
    requests: Vec<String>,
}

struct Setup<'a> {
    functions: Vec<Function<'a>>,
    by_name: BTreeMap<&'a str, Vec<usize>>,
    fixture_names: BTreeSet<String>,
    /// Bases each class of the file spells, by its dotted name.
    bases: BTreeMap<String, Vec<String>>,
    at_import: CodeFacts,
    /// Fixtures a `usefixtures` mark of the file requests.
    marked: Vec<String>,
    imports: &'a [PythonImport],
}

impl<'a> Setup<'a> {
    fn new(source: &str, module: &'a [Stmt], imports: &'a [PythonImport]) -> Self {
        let mut setup = Self {
            functions: Vec::new(),
            by_name: BTreeMap::new(),
            fixture_names: BTreeSet::new(),
            bases: BTreeMap::new(),
            at_import: CodeFacts::default(),
            marked: if source.contains("usefixtures") {
                usefixtures_names_in_text(source)
            } else {
                Vec::new()
            },
            imports,
        };
        setup.read_suite(module, "", &fixture_aliases(imports));
        for (at, function) in setup.functions.iter().enumerate() {
            setup.by_name.entry(function.name).or_default().push(at);
            if let Some(fixture) = &function.fixture {
                setup.fixture_names.extend(fixture.names.iter().cloned());
            }
        }
        setup
    }

    fn read_suite(&mut self, suite: &'a [Stmt], class: &str, aliases: &[String]) {
        for stmt in suite {
            let (name, decorators, args) = match stmt {
                Stmt::FunctionDef(function) => {
                    (&function.name, &function.decorator_list, &function.args)
                }
                Stmt::AsyncFunctionDef(function) => {
                    (&function.name, &function.decorator_list, &function.args)
                }
                Stmt::ClassDef(inner) => {
                    let name = if class.is_empty() {
                        inner.name.to_string()
                    } else {
                        format!("{class}.{}", inner.name)
                    };
                    self.bases
                        .entry(name.clone())
                        .or_default()
                        .extend(inner.bases.iter().filter_map(callee_text));
                    self.read_suite(&inner.body, &name, aliases);
                    continue;
                }
                Stmt::Import(_) | Stmt::ImportFrom(_) => continue,
                _ => {
                    self.at_import.read(stmt, "");
                    continue;
                }
            };
            let mut facts = CodeFacts::default();
            facts.read(stmt, class);
            facts.parameters = parameter_names(args);
            let fixture = fixture_decorator(decorators, aliases).map(|decorator| {
                let mut names = vec![name.to_string()];
                let mut autouse = false;
                if let Expr::Call(call) = decorator {
                    for keyword in &call.keywords {
                        match keyword.arg.as_deref() {
                            Some("name") => names.push(
                                renamed_to(decorator).unwrap_or_else(|| ANY_FIXTURE.to_string()),
                            ),
                            Some("autouse") => autouse = !is_false(&keyword.value),
                            Some(_) => {}
                            None => autouse = true,
                        }
                    }
                }
                Fixture {
                    names,
                    autouse,
                    requests: parameter_names(args),
                }
            });
            self.functions.push(Function {
                name: name.as_str(),
                class: class.to_string(),
                facts,
                fixture,
            });
        }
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

    fn around(&self, class: &str, wanted: &[String]) -> SetupReplacements {
        let lineage = self.lineage(class);
        let reaches = |function: &Function<'_>| {
            function.class.is_empty() || lineage.contains(&function.class)
        };
        let mut requested: BTreeSet<&str> = wanted
            .iter()
            .chain(&self.marked)
            .map(String::as_str)
            .collect();
        let mut taken: BTreeSet<usize> = BTreeSet::new();
        let mut pending: Vec<usize> = Vec::new();
        for (at, function) in self.functions.iter().enumerate() {
            let hooks: &[&str] = if function.class.is_empty() {
                &MODULE_SETUP_HOOKS
            } else {
                &CLASS_SETUP_HOOKS
            };
            if function.fixture.is_none() && reaches(function) && hooks.contains(&function.name) {
                pending.push(at);
            }
        }
        let mut reached: Vec<&CodeFacts> = vec![&self.at_import];
        self.follow(&self.at_import, &lineage, &mut pending);
        loop {
            // Requests can come from a fixture taken in the last round.
            pending.extend(
                self.functions
                    .iter()
                    .enumerate()
                    .filter_map(|(at, function)| {
                        let fixture = function.fixture.as_ref()?;
                        let runs = fixture.autouse
                            || requested.contains(ANY_FIXTURE)
                            || fixture.names.iter().any(|name| {
                                name == ANY_FIXTURE || requested.contains(name.as_str())
                            });
                        (runs && reaches(function) && !taken.contains(&at)).then_some(at)
                    }),
            );
            if pending.is_empty() {
                break;
            }
            while let Some(at) = pending.pop() {
                let Some(function) = self.functions.get(at) else {
                    continue;
                };
                if !taken.insert(at) {
                    continue;
                }
                if let Some(fixture) = &function.fixture {
                    requested.extend(fixture.requests.iter().map(String::as_str));
                }
                reached.push(&function.facts);
                self.follow(&function.facts, &lineage, &mut pending);
            }
            pending.retain(|at| !taken.contains(at));
        }
        self.answer(&reached)
    }

    /// Queue the functions of this file `facts` calls.
    fn follow(&self, facts: &CodeFacts, lineage: &BTreeSet<String>, pending: &mut Vec<usize>) {
        for call in &facts.calls {
            for at in self.by_name.get(call.last_name()).into_iter().flatten() {
                let Some(function) = self.functions.get(*at) else {
                    continue;
                };
                if match call.callee.rsplit_once('.') {
                    None => function.class.is_empty(),
                    Some((receiver, _)) => {
                        !function.class.is_empty()
                            && (lineage.contains(&function.class) || receiver == function.class)
                    }
                } {
                    pending.push(*at);
                }
            }
        }
    }

    fn answer(&self, reached: &[&CodeFacts]) -> SetupReplacements {
        let mut answer = SetupReplacements::default();
        // A followed helper that hands its own parameter on: what its callers
        // hand it may be replaced too.
        let hands_on = reached.iter().any(|facts| {
            facts.calls.iter().any(|call| {
                call.may_write
                    && !self.defines(call)
                    && call
                        .handed
                        .iter()
                        .any(|name| facts.parameters.contains(name))
            })
        });
        let mut aliases: Vec<&(String, String)> = Vec::new();
        for facts in reached {
            answer.replaced.merge(&facts.replaced);
            aliases.extend(&facts.aliases);
            for call in facts.calls.iter().filter(|call| call.may_write) {
                if !self.defines(call) {
                    answer.replaced.names.extend(call.spelled.iter().cloned());
                }
                if hands_on || !self.defines(call) {
                    answer.handed.extend(call.handed.iter().cloned());
                }
            }
        }
        // `target = Stats` before `install(target)`, and imports under
        // another name.
        loop {
            let before = answer.handed.len();
            for (alias, value) in &aliases {
                if answer.handed.contains(alias) {
                    answer.handed.insert(value.clone());
                }
            }
            for import in self.imports {
                if answer.handed.contains(&import.alias) {
                    answer.handed.insert(import.imported.clone());
                }
            }
            if answer.handed.len() == before {
                return answer;
            }
        }
    }

    /// Whether `call` runs a function this file defines, which is followed.
    fn defines(&self, call: &Call) -> bool {
        self.by_name.contains_key(call.last_name())
    }
}

/// What one piece of code writes, calls and binds.
#[derive(Default)]
struct CodeFacts {
    replaced: Replaced,
    calls: Vec<Call>,
    /// `alias = Name` bindings.
    aliases: Vec<(String, String)>,
    parameters: Vec<String>,
}

struct Call {
    callee: String,
    /// A function of another file called this way may replace what it is
    /// handed.
    may_write: bool,
    /// Bare names, last names of dotted arguments and words of string ones.
    handed: Vec<String>,
    /// Keywords and whole string arguments: what it may write under.
    spelled: Vec<String>,
}

impl Call {
    fn last_name(&self) -> &str {
        self.callee.rsplit('.').next().unwrap_or(&self.callee)
    }
}

/// Where a call stands.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CallUse {
    /// The whole statement, so it runs only for its effect.
    Statement,
    /// The whole value of an assignment: it may write as well as return. Its
    /// strings are read as data (`TEXT = dedent("Stats ..")`).
    Kept,
    /// Part of another expression.
    Nested,
}

impl CodeFacts {
    fn read(&mut self, stmt: &Stmt, class: &str) {
        let suite = std::slice::from_ref(stmt);
        self.replaced.read(suite, !class.is_empty());
        visit_statements(suite, &mut |stmt| match stmt {
            Stmt::Expr(statement) => {
                if let Some(call) = called(&statement.value) {
                    self.push_call(call, CallUse::Statement);
                }
            }
            Stmt::Assign(assign) => {
                let value = match assign.value.as_ref() {
                    Expr::Name(name) => Some(name.id.to_string()),
                    Expr::Attribute(attribute) => Some(attribute.attr.to_string()),
                    _ => None,
                };
                // `ORIGINAL = install(Stats)` may write as well as return;
                // `CLIENT = Client(Stats)` builds an object from the class.
                if let Some(call) = called(&assign.value)
                    && !callee_text(&call.func).is_some_and(|callee| names_a_class(&callee))
                {
                    self.push_call(call, CallUse::Kept);
                }
                if let Some(value) = value {
                    self.aliases
                        .extend(assign.targets.iter().filter_map(|target| match target {
                            Expr::Name(name) => Some((name.id.to_string(), value.clone())),
                            _ => None,
                        }));
                }
            }
            _ => {}
        });
        visit_exprs_in_statements(suite, &mut |expr| {
            if let Expr::Call(call) = expr {
                self.push_call(call, CallUse::Nested);
            }
        });
    }

    fn push_call(&mut self, call: &ast::ExprCall, call_use: CallUse) {
        let Some(callee) = callee_text(&call.func) else {
            return;
        };
        let last = callee.rsplit('.').next().unwrap_or(&callee);
        let may_write = call_use != CallUse::Nested && !only_reads(last);
        let spells = may_write && call_use == CallUse::Statement;
        let mut handed = Vec::new();
        let mut spelled = Vec::new();
        for argument in call
            .args
            .iter()
            .chain(call.keywords.iter().map(|keyword| &keyword.value))
            .filter(|_| may_write)
        {
            match argument {
                Expr::Name(name) => handed.push(name.id.to_string()),
                Expr::Attribute(attribute) => handed.push(attribute.attr.to_string()),
                Expr::Constant(constant) if spells => {
                    if let Constant::Str(text) = &constant.value {
                        handed.extend(
                            text.split(|ch: char| !super::is_python_identifier_char(ch))
                                .filter(|word| !word.is_empty())
                                .map(str::to_string),
                        );
                        spelled.extend(text.rsplit('.').next().map(str::to_string));
                    }
                }
                _ => {}
            }
        }
        if spells {
            spelled.extend(
                call.keywords
                    .iter()
                    .filter_map(|keyword| keyword.arg.as_ref())
                    .map(ToString::to_string),
            );
        }
        self.calls.push(Call {
            callee,
            may_write,
            handed,
            spelled,
        });
    }
}

/// The call that is the whole of `value`, awaited or not.
fn called(value: &Expr) -> Option<&ast::ExprCall> {
    match value {
        Expr::Call(call) => Some(call),
        Expr::Await(awaited) => called(&awaited.value),
        _ => None,
    }
}

fn names_a_class(callee: &str) -> bool {
    let last = callee.rsplit('.').next().unwrap_or(callee);
    last.trim_start_matches('_')
        .starts_with(|ch: char| ch.is_uppercase())
}

/// Calls that check or print what they are handed.
fn only_reads(name: &str) -> bool {
    name.starts_with("assert") || matches!(name, "print" | "importorskip")
}

fn is_false(expr: &Expr) -> bool {
    matches!(expr, Expr::Constant(constant) if constant.value == Constant::Bool(false))
}

#[cfg(test)]
mod tests;
