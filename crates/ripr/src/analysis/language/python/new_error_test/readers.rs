//! Whether every way a test can reach a function is one that shows no test
//! checks what the function raises (#22006).
//!
//! The answer is "no check" only for code this module reads completely.
//! Starting from the function, each definition that names it must do so in a
//! plain call that nothing around it can catch, and then its own name is
//! followed the same way. A reference that is anything else (a value handed to
//! a helper, a decorator, a table, a dunder method, a string) may lead to a
//! test that names nothing on the way, so a check may exist.

use super::super::module_constants::{
    mentions_identifier, visit_exprs_in_statements, visit_statements, walk_expr,
};
use super::super::source_facts::parse_module_result;
use super::super::source_utils::{
    SourceText, is_test_file, line_for_range_end, line_for_range_start,
};
use rustpython_parser::ast::{self, Constant, Expr, Mod, Ranged, Stmt};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// How many names that lead to the function are followed before the search for
/// an existing check gives up.
const MAX_LEADING_NAMES: usize = 200;

/// Whether some test may already check that a call of `owner` raises. `owner`
/// is `(file, name, first line)`.
pub(super) fn exception_check_may_exist(
    owner: (&Path, &str, usize),
    sources: &HashMap<PathBuf, String>,
) -> bool {
    let (owner_file, owner_name, _) = owner;
    if looks_names_up(owner_file, sources) {
        return true;
    }
    let mut leading: BTreeSet<String> = BTreeSet::from([owner_name.to_string()]);
    let mut frontier = vec![owner_name.to_string()];
    let mut modules: BTreeMap<&Path, Option<Module<'_>>> = BTreeMap::new();
    while let Some(name) = frontier.pop() {
        // A console script or `python -m` runs it without a name in Python.
        if name == "main" || leading.len() > MAX_LEADING_NAMES {
            return true;
        }
        for (file, source) in sources {
            if !mentions_identifier(source, &name) {
                continue;
            }
            let Some(module) = modules
                .entry(file.as_path())
                .or_insert_with(|| Module::parse(file, source))
            else {
                return true;
            };
            let Some(leads) = module.leads_from(&name, owner, sources) else {
                return true;
            };
            for lead in leads {
                if leading.insert(lead.clone()) {
                    frontier.push(lead);
                }
            }
        }
    }
    false
}

/// Whether a test file, or the function's own file, can find a function by a
/// name it computes, or a pytest hook can change how a test ends.
fn looks_names_up(owner_file: &Path, sources: &HashMap<PathBuf, String>) -> bool {
    sources.iter().any(|(file, source)| {
        let test_file = is_test_source(file);
        (test_file || file == owner_file)
            && [
                "getattr", "globals", "vars", "dir", "__dict__", "eval", "exec",
            ]
            .iter()
            .any(|word| mentions_identifier(source, word))
            && (!test_file || names_exception_check(source))
            || file.ends_with("conftest.py")
                && (source.contains("pytest_runtest_") || source.contains("pytest_pyfunc_call"))
    })
}

fn is_test_source(file: &Path) -> bool {
    is_test_file(file) || file.ends_with("conftest.py")
}

pub(super) fn names_exception_check(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "raise",
        "except",
        "xfail",
        "exit_code",
        "returncode",
        "error",
        "stderr",
        "fail",
    ]
    .iter()
    .any(|word| lower.contains(word))
}

struct Module<'a> {
    body: Vec<Stmt>,
    source: &'a str,
    text: SourceText<'a>,
    test_file: bool,
}

/// Where a function is defined, as far as it decides who can call it.
struct Place<'a> {
    class: Option<&'a ast::StmtClassDef>,
}

impl<'a> Module<'a> {
    fn parse(file: &Path, source: &'a str) -> Option<Self> {
        let Ok(Mod::Module(module)) = parse_module_result(file, source) else {
            return None;
        };
        Some(Self {
            body: module.body,
            source,
            text: SourceText::new(source),
            test_file: is_test_source(file),
        })
    }

    /// The names under which this file's definitions pass a raise of `name`
    /// on, or `None` when a use of `name` here cannot be read completely.
    fn leads_from(
        &self,
        name: &str,
        owner: (&Path, &str, usize),
        sources: &HashMap<PathBuf, String>,
    ) -> Option<Vec<String>> {
        if self.test_file && self.source.contains("xfail") {
            return None;
        }
        let mut leads = Vec::new();
        for stmt in &self.body {
            if !self.mentions(stmt, name) {
                continue;
            }
            match stmt {
                Stmt::ClassDef(class) => {
                    let header: usize = class
                        .bases
                        .iter()
                        .chain(class.keywords.iter().map(|keyword| &keyword.value))
                        .chain(&class.decorator_list)
                        .map(|expr| self.mention_count(expr, name))
                        .sum();
                    if header > 0 || class.name.as_str() == name {
                        return None;
                    }
                    for member in &class.body {
                        if self.mentions(member, name) {
                            leads.extend(self.member_lead(
                                member,
                                &Place { class: Some(class) },
                                name,
                                owner,
                                sources,
                            )?);
                        }
                    }
                }
                Stmt::Assign(assign)
                    if !self.test_file
                        && matches!(assign.targets.as_slice(),
                            [Expr::Name(target)] if target.id.as_str() == "__all__") => {}
                // Runs on import, so a raise there fails every test.
                Stmt::Assign(_) | Stmt::Assert(_) | Stmt::Expr(_) if self.test_file => {
                    self.every_use_is_a_call(stmt, name, sources)?;
                }
                _ => leads.extend(self.member_lead(
                    stmt,
                    &Place { class: None },
                    name,
                    owner,
                    sources,
                )?),
            }
        }
        Some(leads)
    }

    fn member_lead(
        &self,
        stmt: &Stmt,
        place: &Place<'_>,
        name: &str,
        owner: (&Path, &str, usize),
        sources: &HashMap<PathBuf, String>,
    ) -> Option<Option<String>> {
        let Stmt::FunctionDef(function) = stmt else {
            return (is_docstring(stmt) || self.only_imports(stmt, name)).then_some(None);
        };
        let own_name = function.name.as_str();
        if owner.1 == name
            && own_name == name
            && line_for_range_start(&self.text, function.range) == owner.2
        {
            // The function itself: it may not call itself, nor show the raise
            // in a doctest. Its other examples show returned values.
            let text = self.lines(stmt);
            let examples = match function.body.first() {
                Some(first @ Stmt::Expr(shown))
                    if matches!(shown.value.as_ref(), Expr::Constant(_)) =>
                {
                    self.uses(first, name)
                }
                _ => 0,
            };
            return (count(&text, name) == 1 + examples && !text.contains("Traceback"))
                .then_some(None);
        }
        // Another function of the same name that does not use it.
        if own_name == name && self.uses(stmt, name) == 1 {
            return Some(None);
        }
        let dunder = own_name.starts_with("__");
        let decorated = if self.test_file {
            !function.decorator_list.iter().all(pytest_decorator)
        } else {
            !function.decorator_list.iter().all(|decorator| {
                matches!(decorator, Expr::Name(name)
                    if matches!(name.id.as_str(), "staticmethod" | "classmethod"))
            })
        };
        // A base class may call a method it declares under another name.
        let framework_class = place.class.is_some_and(|class| {
            if self.test_file {
                !class.decorator_list.iter().all(pytest_decorator)
            } else {
                !plain_class(class)
            }
        });
        if dunder
            || decorated
            || framework_class
            || self.test_file && names_exception_check(&self.lines(stmt))
        {
            return None;
        }
        self.every_use_is_a_call(stmt, name, sources)?;
        let test = self.test_file && own_name.starts_with("test");
        Some((!test).then(|| own_name.to_string()))
    }

    /// `Some` when every mention of `name` in `stmt` is a plain call that
    /// nothing in `stmt` can catch, an import under the same name, or prose.
    fn every_use_is_a_call(
        &self,
        stmt: &Stmt,
        name: &str,
        sources: &HashMap<PathBuf, String>,
    ) -> Option<()> {
        let body = std::slice::from_ref(stmt);
        let mut calls = 0;
        let mut lazy = false;
        visit_exprs_in_statements(body, &mut |expr| match expr {
            Expr::Call(call) if refers_to(&call.func, name) => calls += 1,
            Expr::Lambda(lambda) => {
                walk_expr(&lambda.body, &mut |inner| lazy |= refers_to(inner, name));
            }
            Expr::Yield(_) | Expr::YieldFrom(_) | Expr::Await(_) | Expr::GeneratorExp(_) => {
                lazy = true;
            }
            _ => {}
        });
        let mut other = 0;
        visit_statements(body, &mut |inner| {
            let enclosed = matches!(
                inner,
                Stmt::Try(_) | Stmt::TryStar(_) | Stmt::With(_) | Stmt::AsyncWith(_)
            ) || !std::ptr::eq(inner, stmt)
                && matches!(
                    inner,
                    Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_)
                );
            lazy |= enclosed && self.mentions(inner, name);
            if self.only_imports(inner, name) && !matches!(inner, Stmt::If(_)) {
                other += count(&self.lines(inner), name);
            }
            // `benchmark(area, 2, 3)`: code outside the workspace runs it, and
            // the test keeps nothing that could show how it ended.
            if self.test_file
                && let Stmt::Expr(statement) = inner
                && let Expr::Call(call) = statement.value.as_ref()
                && let Expr::Name(runner) = call.func.as_ref()
                && runner.id.as_str() != name
                && !defined_in_workspace(&runner.id, sources)
            {
                other += call
                    .args
                    .iter()
                    .filter(|argument| refers_to(argument, name))
                    .count();
            }
        });
        if let Stmt::FunctionDef(function) = stmt {
            other += self.docstring_mentions(&function.body, name);
        }
        (!lazy && self.uses(stmt, name) == calls + other).then_some(())
    }

    /// An import that keeps the name, also under `if TYPE_CHECKING:`.
    fn only_imports(&self, stmt: &Stmt, name: &str) -> bool {
        let keeps = |names: &[ast::Alias]| {
            names.iter().all(|alias| {
                alias.asname.as_ref().is_none_or(|given| {
                    given == &alias.name
                        || !mentions_identifier(&alias.name, name) && given.as_str() != name
                })
            })
        };
        match stmt {
            Stmt::Import(import) => keeps(&import.names),
            Stmt::ImportFrom(import) => keeps(&import.names),
            Stmt::If(node) => {
                node.orelse.is_empty()
                    && self.mention_count(&node.test, name) == 0
                    && node.body.iter().all(|inner| {
                        matches!(inner, Stmt::Import(_) | Stmt::ImportFrom(_))
                            && self.only_imports(inner, name)
                    })
            }
            _ => false,
        }
    }

    /// Mentions of `name` in a docstring that holds no example.
    fn docstring_mentions(&self, body: &[Stmt], name: &str) -> usize {
        match body.first() {
            Some(first) if is_docstring(first) => count(&self.lines(first), name),
            _ => 0,
        }
    }

    /// The mentions of `name` in a definition or statement.
    fn uses(&self, stmt: &Stmt, name: &str) -> usize {
        count(&self.lines(stmt), name)
    }

    fn mentions(&self, stmt: &Stmt, name: &str) -> bool {
        self.uses(stmt, name) > 0
    }

    fn mention_count(&self, expr: &Expr, name: &str) -> usize {
        let start = line_for_range_start(&self.text, expr.range());
        let end = line_for_range_end(&self.text, expr.range());
        count(&self.line_range(start, end), name)
    }

    fn lines(&self, stmt: &Stmt) -> String {
        let decorators = match stmt {
            Stmt::FunctionDef(function) => function.decorator_list.as_slice(),
            Stmt::AsyncFunctionDef(function) => function.decorator_list.as_slice(),
            Stmt::ClassDef(class) => class.decorator_list.as_slice(),
            _ => &[],
        };
        let start = decorators
            .iter()
            .map(|decorator| line_for_range_start(&self.text, decorator.range()))
            .chain([line_for_range_start(&self.text, stmt.range())])
            .min()
            .unwrap_or_default();
        self.line_range(start, line_for_range_end(&self.text, stmt.range()))
    }

    fn line_range(&self, start: usize, end: usize) -> String {
        self.source
            .lines()
            .skip(start.saturating_sub(1))
            .take((end + 1).saturating_sub(start))
            .map(|line| format!("{}\n", without_comment(line)))
            .collect()
    }
}

/// The line up to a `#` that no quote can hold.
fn without_comment(line: &str) -> &str {
    line.split_once('#')
        .filter(|(code, _)| {
            code.matches('"').count() % 2 == 0 && code.matches('\'').count() % 2 == 0
        })
        .map_or(line, |(code, _)| code)
}

fn count(text: &str, name: &str) -> usize {
    text.split(|ch: char| !(ch == '_' || ch.is_alphanumeric()))
        .filter(|word| *word == name)
        .count()
}

fn refers_to(expr: &Expr, name: &str) -> bool {
    match expr {
        Expr::Name(found) => found.id.as_str() == name,
        Expr::Attribute(found) => found.attr.as_str() == name,
        _ => false,
    }
}

/// A string on its own that is no doctest.
fn is_docstring(stmt: &Stmt) -> bool {
    matches!(stmt, Stmt::Expr(text) if matches!(text.value.as_ref(),
        Expr::Constant(constant) if matches!(&constant.value, Constant::Str(text) if !text.contains(">>>"))))
}

/// `@pytest.fixture` or `@pytest.mark.<name>`, called or not.
fn pytest_decorator(decorator: &Expr) -> bool {
    let named = match decorator {
        Expr::Call(call) => call.func.as_ref(),
        other => other,
    };
    let Expr::Attribute(outer) = named else {
        return false;
    };
    match outer.value.as_ref() {
        Expr::Name(module) => module.id.as_str() == "pytest" && outer.attr.as_str() == "fixture",
        Expr::Attribute(mark) => {
            mark.attr.as_str() == "mark"
                && matches!(mark.value.as_ref(), Expr::Name(module) if module.id.as_str() == "pytest")
        }
        _ => false,
    }
}

/// A class nothing but its own code decides the behavior of.
pub(super) fn plain_class(class: &ast::StmtClassDef) -> bool {
    class.decorator_list.is_empty()
        && class.keywords.is_empty()
        && class
            .bases
            .iter()
            .all(|base| matches!(base, Expr::Name(name) if name.id.as_str() == "object"))
}

fn defined_in_workspace(name: &str, sources: &HashMap<PathBuf, String>) -> bool {
    sources.values().any(|source| {
        mentions_identifier(source, name)
            && source.lines().any(|line| {
                let line = line.trim_start();
                let line = line.strip_prefix("async ").unwrap_or(line);
                let defined = |keyword: &str| {
                    line.strip_prefix(keyword)
                        .is_some_and(|rest| mentions_identifier(first_word(rest), name))
                };
                defined("def ")
                    || defined("class ")
                    || line.contains(&format!("as {name}"))
                    || line.contains(&format!("name=\"{name}\""))
                    || line.strip_prefix(name).is_some_and(|rest| {
                        let rest = rest.trim_start();
                        rest.starts_with([':', ',']) || rest.starts_with('=')
                    })
            })
    })
}

fn first_word(text: &str) -> &str {
    text.split(|ch: char| !(ch == '_' || ch.is_alphanumeric()))
        .next()
        .unwrap_or_default()
}
