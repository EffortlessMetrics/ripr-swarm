//! A test that holds on the new version of a function and fails on the old one
//! notices the edit, whatever the changed line looks like (#23493).
//!
//! ```python
//! def f(s):
//!     return 3 if len(s) > 3 else 2   # was: 1 if len(s) > 3 else 2
//!
//! def test_f():
//!     assert f("abcd") == 3
//! ```
//!
//! No textual rule ties the call to the changed value. Running the asserted
//! expression on both versions does. A test is read from its plain start:
//! assignments, calls, assertions and loops over them, up to the first other
//! statement. One read to its end whose assertions all hold on both versions
//! does not notice the edit; the rest are left to the other readers.

use super::super::module_constants::{visit_exprs_in_statements, visit_statements, walk_expr};
use super::super::module_parse::parse_module_shared;
use super::super::owner_result_field::dedent;
use super::super::related_tests::PythonRelatedCandidate;
use super::super::{PythonOwner, PythonTest};
use super::witness::{may_replace, rows, spellings, with_versions};
use super::{BTreeSet, Module, Names, Run, Value, WitnessSite, bind};
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};
use std::path::Path;

/// Rows of a parametrized test. One with more is not read.
const MAX_ROWS: usize = 64;

/// The built-ins an asserted expression may call beside the function.
const READING: [&str; 16] = [
    "len", "str", "repr", "list", "tuple", "bool", "int", "float", "abs", "round", "sorted", "sum",
    "min", "max", "any", "all",
];

/// Statements run for one row. A test that runs more is not read to its end.
const MAX_STEPS: usize = 256;

/// Whether the edit leaves every condition of the line's conditional
/// expressions alone: `1 if len(s) > 3 else 2` made `3 if len(s) > 3 else 2`.
pub(in super::super) fn keeps_the_conditions(new_line: &str, old_line: &str) -> bool {
    match (conditions(new_line), conditions(old_line)) {
        (Some(new), Some(old)) => !new.is_empty() && new == old,
        _ => false,
    }
}

fn conditions(line: &str) -> Option<Vec<String>> {
    let line = line.trim();
    let parsed = parse_module_shared(Path::new("<line>"), line).ok()?;
    let Mod::Module(module) = parsed.as_ref() else {
        return None;
    };
    let whole = match module.body.as_slice() {
        [Stmt::Return(returned)] => returned.value.as_deref()?,
        [Stmt::Assign(assign)] => &assign.value,
        [Stmt::Expr(expression)] => &expression.value,
        _ => return None,
    };
    let mut found = Vec::new();
    walk_expr(whole, &mut |part| {
        if let Expr::IfExp(choice) = part {
            let range = choice.test.range();
            let text = line.get(usize::from(range.start())..usize::from(range.end()));
            found.push(text.unwrap_or_default().split_whitespace().collect());
        }
    });
    Some(found)
}

/// What running the related tests on both versions shows.
pub(in super::super) enum Told<'a> {
    /// An assertion holds on the new version and fails on the old one.
    Apart,
    /// None of the tests read to the end notices the edit. These were not read
    /// to the end.
    Unread(Vec<PythonRelatedCandidate<'a>>),
}

/// What one test, or one row of it, shows.
#[derive(Clone, Copy)]
struct Reading {
    /// An assertion fails on the old version.
    told: bool,
    /// Every statement was read.
    whole: bool,
}

/// Runs the related tests of `owner` on both versions of the changed line.
pub(in super::super) fn tests_tell<'a>(
    owner: &PythonOwner,
    site: WitnessSite<'_>,
    candidates: &[PythonRelatedCandidate<'a>],
    owners: &[PythonOwner],
) -> Told<'a> {
    let read = || {
        let module = owners
            .iter()
            .find(|module| module.is_module_owner() && module.file == owner.file)?;
        with_versions(owner, site, |old, new| {
            let mut unread = Vec::new();
            for candidate in candidates {
                let mut names = BTreeSet::new();
                let plain = candidate.relation.uses_oracle() && candidate.forwarder.is_none();
                let reading = plain
                    .then(|| test_reading(owner, candidate, (old, new), &mut names))
                    .flatten();
                // How the test spells the function itself is settled.
                names.remove(&owner.name);
                let reading = reading.filter(|_| {
                    !names.iter().any(|name| {
                        module.foreign_writes.may_rebind(name, &owner.file)
                            || may_replace(candidate.test, name)
                    })
                });
                match reading {
                    Some(Reading { told: true, .. }) => return Some(Told::Apart),
                    Some(Reading { whole: true, .. }) => {}
                    _ => unread.push(*candidate),
                }
            }
            Some(Told::Unread(unread))
        })
    };
    read().unwrap_or_else(|| Told::Unread(candidates.to_vec()))
}

fn test_reading(
    owner: &PythonOwner,
    candidate: &PythonRelatedCandidate<'_>,
    (old, new): (&Module<'_>, &Module<'_>),
    read: &mut BTreeSet<String>,
) -> Option<Reading> {
    let test = candidate.test;
    // Only the name the module gives the function is one its code knows.
    if !spellings(owner, test)?.names.contains(&owner.name) {
        return None;
    }
    let text = dedent(&test.body_text);
    let parsed = parse_module_shared(&test.file, &text).ok()?;
    let Mod::Module(module) = parsed.as_ref() else {
        return None;
    };
    let [Stmt::FunctionDef(function)] = module.body.as_slice() else {
        return None;
    };
    let rows = rows(test, MAX_ROWS + 1);
    if rows.is_empty() || rows.len() > MAX_ROWS {
        return None;
    }
    let mut all = Reading {
        told: false,
        whole: true,
    };
    for row in rows {
        // A parameter without a value in the row is a fixture.
        let one = row_reading(owner, &function.body, (old, new), row, read)?;
        all.told |= one.told;
        all.whole &= one.whole;
    }
    Some(all)
}

/// Runs the start of the test body for one row. `None` when an assertion does
/// not hold on the new version.
fn row_reading(
    owner: &PythonOwner,
    body: &[Stmt],
    modules: (&Module<'_>, &Module<'_>),
    row: Names,
    read: &mut BTreeSet<String>,
) -> Option<Reading> {
    let mut row = Row {
        owner,
        modules,
        names: (row.clone(), row),
        told: false,
        steps: 0,
        read,
    };
    let whole = row.runs(body)?;
    Some(Reading {
        told: row.told,
        whole,
    })
}

/// One row of a test, run on both versions side by side.
struct Row<'r, 'a> {
    owner: &'r PythonOwner,
    modules: (&'r Module<'a>, &'r Module<'a>),
    /// What the test has bound, with the old and with the new function.
    names: (Names, Names),
    told: bool,
    steps: usize,
    read: &'r mut BTreeSet<String>,
}

impl Row<'_, '_> {
    /// Whether every statement was read, up to the first that was not. `None`
    /// when an assertion does not hold on the new version.
    fn runs(&mut self, body: &[Stmt]) -> Option<bool> {
        for statement in body {
            self.steps += 1;
            if self.steps > MAX_STEPS {
                return Some(false);
            }
            let (target, expression) = match statement {
                Stmt::Pass(_) => continue,
                Stmt::Expr(expression) => (None, expression.value.as_ref()),
                Stmt::Assert(assertion) => (None, assertion.test.as_ref()),
                Stmt::Assign(assign) => match assign.targets.as_slice() {
                    [Expr::Name(name)] if name.id.as_str() == self.owner.name => return None,
                    [target @ Expr::Name(_)] => (Some(target), assign.value.as_ref()),
                    _ => return Some(false),
                },
                Stmt::For(each) => {
                    if self.passes(each)? {
                        continue;
                    }
                    return Some(false);
                }
                _ => return Some(false),
            };
            let (before, after) = self.values(expression);
            if matches!(statement, Stmt::Assert(_))
                && after.as_ref().is_some_and(|holds| !holds.truth())
            {
                return None;
            }
            let (Some(before), Some(after)) = (before, after) else {
                return Some(false);
            };
            if let Some(target) = target {
                bind(target, before, &mut self.names.0)?;
                bind(target, after, &mut self.names.1)?;
            } else if matches!(statement, Stmt::Assert(_)) {
                self.told |= !before.truth();
            }
        }
        Some(true)
    }

    /// Runs `for n, wanted in [(5, 15), (2, 0)]:` item by item, where both
    /// versions walk the same number of items.
    fn passes(&mut self, each: &ast::StmtFor) -> Option<bool> {
        let mut binds_the_owner = false;
        walk_expr(&each.target, &mut |part| {
            binds_the_owner |=
                matches!(part, Expr::Name(name) if name.id.as_str() == self.owner.name);
        });
        if binds_the_owner {
            return None;
        }
        let items = |value| match value {
            Some(Value::List(items) | Value::Tuple(items)) => Some(items),
            _ => None,
        };
        let (before, after) = self.values(&each.iter);
        let (Some(before), Some(after)) = (items(before), items(after)) else {
            return Some(false);
        };
        if before.len() != after.len() || !each.orelse.is_empty() {
            return Some(false);
        }
        for (before, after) in before.into_iter().zip(after) {
            if bind(&each.target, before, &mut self.names.0).is_none()
                || bind(&each.target, after, &mut self.names.1).is_none()
            {
                return Some(false);
            }
            if !self.runs(&each.body)? {
                return Some(false);
            }
        }
        Some(true)
    }

    fn values(&mut self, expression: &Expr) -> (Option<Value>, Option<Value>) {
        let (old, new) = self.modules;
        (
            value(self.owner, old, expression, &self.names.0, self.read),
            value(self.owner, new, expression, &self.names.1, self.read),
        )
    }
}

/// Whether `test` never takes a part or another shape of what the function
/// returns: `sorted(f(9))`, `f(9)[0]`, `f(9).upper()` or `f(9) * 0` may be the
/// same on both versions. A local that holds the result counts as the result.
pub(in super::super) fn compares_whole_results(owner: &PythonOwner, test: &PythonTest) -> bool {
    let text = dedent(&test.body_text);
    let Ok(parsed) = parse_module_shared(&test.file, &text) else {
        return false;
    };
    let Mod::Module(module) = parsed.as_ref() else {
        return false;
    };
    let aliases = spellings(owner, test).map(|spelled| spelled.names);
    let own = |callee: &Expr| match callee {
        Expr::Name(name) => {
            name.id.as_str() == owner.name
                || aliases
                    .as_ref()
                    .is_some_and(|names| names.iter().any(|known| known == name.id.as_str()))
        }
        Expr::Attribute(method) => method.attr.as_str() == owner.name,
        _ => false,
    };
    let mut results: BTreeSet<String> = BTreeSet::new();
    visit_statements(&module.body, &mut |statement| {
        let (targets, value) = match statement {
            Stmt::Assign(assign) => (assign.targets.as_slice(), assign.value.as_ref()),
            Stmt::For(each) => (std::slice::from_ref(&*each.target), each.iter.as_ref()),
            _ => return,
        };
        if holds(value, &own, &results) {
            for target in targets {
                walk_expr(target, &mut |part| {
                    if let Expr::Name(name) = part {
                        results.insert(name.id.to_string());
                    }
                });
            }
        }
    });
    let holds_result = |part: &Expr| holds(part, &own, &results);
    let mut whole = true;
    visit_exprs_in_statements(&module.body, &mut |part| {
        whole &= match part {
            // What the function is given is no result, unless it calls itself.
            Expr::Call(call) if own(&call.func) => true,
            Expr::Call(call) => {
                let asserts = matches!(call.func.as_ref(), Expr::Attribute(method)
                    if method.attr.starts_with("assert"));
                asserts || !call.args.iter().any(holds_result)
            }
            Expr::Attribute(attribute) => !holds_result(&attribute.value),
            Expr::Subscript(subscript) => !holds_result(&subscript.value),
            Expr::BinOp(_) | Expr::UnaryOp(_) => !holds_result(part),
            _ => true,
        };
    });
    whole
}

/// Whether `part` holds a call that `own` knows, or one of the names.
fn holds(part: &Expr, own: &impl Fn(&Expr) -> bool, names: &BTreeSet<String>) -> bool {
    let mut holds = false;
    walk_expr(part, &mut |inner| {
        holds |= match inner {
            Expr::Call(call) => own(&call.func),
            Expr::Name(name) => names.contains(name.id.as_str()),
            _ => false,
        }
    });
    holds
}

/// The value of a test's expression, whose calls of the function run in
/// `module`. `None` when it uses a name that is neither bound in the test, nor
/// the function, nor a reading built-in.
fn value(
    owner: &PythonOwner,
    module: &Module<'_>,
    expression: &Expr,
    names: &Names,
    read: &mut BTreeSet<String>,
) -> Option<Value> {
    let mut known = true;
    let mut called: Vec<ast::text_size::TextSize> = Vec::new();
    walk_expr(expression, &mut |part| match part {
        Expr::Call(call) => match call.func.as_ref() {
            Expr::Name(name) => {
                let id = name.id.as_str();
                known &= !names.contains_key(id)
                    && (id == owner.name
                        || READING.contains(&id) && !module.functions.contains_key(id));
                called.push(name.range.start());
            }
            // A method of a plain value. Its receiver is looked at below.
            Expr::Attribute(_) => {}
            _ => known = false,
        },
        Expr::Lambda(_)
        | Expr::Await(_)
        | Expr::ListComp(_)
        | Expr::SetComp(_)
        | Expr::DictComp(_)
        | Expr::GeneratorExp(_)
        | Expr::NamedExpr(_) => known = false,
        _ => {}
    });
    walk_expr(expression, &mut |part| {
        if let Expr::Name(name) = part {
            known &= names.contains_key(name.id.as_str()) || called.contains(&name.range.start());
        }
    });
    if !known {
        return None;
    }
    let mut run = Run::new(module);
    let value = run.value(expression, names);
    read.extend(run.read);
    value
}

#[cfg(test)]
mod tests;
