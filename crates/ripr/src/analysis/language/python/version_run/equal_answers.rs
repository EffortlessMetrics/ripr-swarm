//! Withholds credit where every tested call gets the same value from both
//! versions of a function.
//!
//! ```python
//! def f(text):
//!     return text.replace("a", "b", 1)   # was: text.replace("a", "b")
//!
//! def test_f():
//!     assert f("ca") == "cb"
//! ```
//!
//! The exact assertion reads the changed value, and it passes on both lines.
//! The reading runs each call the tests make on both versions. It speaks only
//! when it has read every one of them: a call it cannot run, an argument it
//! cannot read, or one call with two answers leaves the credit as it is.
//!
//! A test may also get two answers and look only at a part that is the same in
//! both (`f(1, 2, 3)[-1] == 9`). Such a test is run whole on both versions, and
//! it notices nothing when each of its assertions holds twice.

use super::super::constant_arithmetic::{RunOwnersAndTests, owner_paths_enumerated};
use super::super::module_constants::{body_bound_names, visit_exprs_in_statements};
use super::super::module_parse::parse_module_shared;
use super::super::owner_result_field::dedent;
use super::super::related_tests::PythonRelatedCandidate;
use super::super::term_activation::PythonTermEvidence;
use super::super::{PythonOwner, PythonTest};
use super::telling_input::{Arguments, telling_input};
use super::witness::{
    Spellings, Subject, may_replace, passes_on_both, rows, spellings, with_versions,
};
use super::{BTreeSet, Module, Names, Run, Value, WitnessSite, bind, walk_expr};
use crate::domain::ValueContext;
use crate::value_origins::LocatedValueFact as ValueFact;
use rustpython_parser::ast::{self, Constant, Expr, Mod, Ranged, Stmt};

/// Calls run per finding. A test with more keeps the credit.
const MAX_CALLS: usize = 256;
/// The longest value a message shows.
const SHOWN: usize = 60;

/// The evidence that no related call tells the old line from the new one.
pub(in super::super) fn equal_answers(
    owner: &PythonOwner,
    site: WitnessSite<'_>,
    candidates: &[PythonRelatedCandidate<'_>],
    run: RunOwnersAndTests<'_>,
) -> Option<PythonTermEvidence> {
    let (_, all_tests) = run;
    let tests: Vec<&PythonTest> = all_tests
        .iter()
        .filter(|test| {
            candidates
                .iter()
                .any(|candidate| candidate.test.file == test.file)
        })
        .collect();
    let new_line = site.source.lines().nth(site.line.checked_sub(1)?)?;
    let (seen, telling, unread) = with_versions(owner, site, |old, new| {
        let mut reader = Reader {
            owner,
            old,
            new,
            read: BTreeSet::new(),
            seen: Vec::new(),
            given: Vec::new(),
            differs: None,
            unread: None,
        };
        for test in &tests {
            reader.test(test)?;
        }
        // Another test may give a name the runs read another value.
        let replaced = |name: &String| tests.iter().any(|test| may_replace(test, name));
        if (reader.seen.is_empty() && reader.unread.is_none()) || reader.read.iter().any(replaced) {
            return None;
        }
        if reader.unread.is_some() {
            return Some((reader.seen, None, reader.unread));
        }
        let telling = telling_input(
            owner,
            (old, new),
            &reader.given,
            &[site.old_line_text, new_line],
        );
        Some((reader.seen, telling, None))
    })?;
    // The calls read are all there are.
    if !owner_paths_enumerated(owner, Some(site.source), candidates, run) {
        return None;
    }
    if let Some(unread) = unread {
        let mut observed_values = seen;
        crate::analysis::classify::sort_value_facts(&mut observed_values);
        observed_values.dedup();
        return Some(PythonTermEvidence {
            discriminator: Some(format!("{} == {}", unread.call, unread.new)),
            unread_result: true,
            observed_values,
            reason: format!(
                "no related assertion reads the part of the result that changes (`{}` returns `{}` with the old line and `{}` with the new one)",
                unread.call, unread.old, unread.new
            ),
            infection: "Related tests get a changed result, but each of their assertions holds with the old line and with the new one.".to_string(),
        });
    }
    let shown = seen
        .iter()
        .find(|fact| fact.value.len() <= SHOWN)
        .map(|fact| format!(" (`{}` with both)", fact.value))
        .unwrap_or_default();
    let mut observed_values = seen;
    crate::analysis::classify::sort_value_facts(&mut observed_values);
    observed_values.dedup();
    let next = telling
        .as_ref()
        .map(|input| format!("; {}", input.results))
        .unwrap_or_default();
    Some(PythonTermEvidence {
        discriminator: telling.map(|input| input.input),
        unread_result: false,
        observed_values,
        reason: format!(
            "every related call returns the same value with the old line and with the new one{shown}{next}"
        ),
        infection: "Related tests reach the changed line, but every related call returns the same value with the old line and with the new one.".to_string(),
    })
}

struct Reader<'r, 'a> {
    owner: &'r PythonOwner,
    old: &'r Module<'a>,
    new: &'r Module<'a>,
    /// The names of either module, and of the tests, the runs read.
    read: BTreeSet<String>,
    seen: Vec<ValueFact>,
    /// The arguments of each call.
    given: Vec<Arguments>,
    /// The last call with two answers.
    differs: Option<Unread>,
    /// A call with two answers that its test does not tell apart.
    unread: Option<Unread>,
}

/// A call and what both versions return for it.
struct Unread {
    call: String,
    old: String,
    new: String,
}

/// One test whose body is read statement by statement.
struct Body<'b> {
    test: &'b PythonTest,
    text: &'b str,
    spelled: &'b Spellings,
    /// Nothing in the body could change a list or tell it from its copy.
    only_compares: bool,
    /// Where the calls start that stand alone on one side of `==`.
    compared: BTreeSet<usize>,
    /// The owner calls read so far.
    calls: usize,
}

impl Reader<'_, '_> {
    /// Reads every owner call of `test`. `None` keeps the credit.
    fn test(&mut self, test: &PythonTest) -> Option<()> {
        let text = dedent(&test.body_text);
        // A doctest or an unreadable test keeps the credit only when it may
        // call the owner.
        let named = |name: &str| super::super::admission::mentions_word(&text, name);
        if !named(&self.owner.name)
            && !test
                .imports
                .iter()
                .any(|import| import.imported == self.owner.name && named(&import.alias))
        {
            return Some(());
        }
        let spelled = spellings(self.owner, test)?;
        let parsed = parse_module_shared(&test.file, &text).ok()?;
        let Mod::Module(module) = parsed.as_ref() else {
            return None;
        };
        let [Stmt::FunctionDef(function)] = module.body.as_slice() else {
            return None;
        };
        let bound = body_bound_names(&function.body)?;
        if bound
            .iter()
            .any(|name| spelled.names.contains(name) || spelled.modules.contains(name))
        {
            return None;
        }
        let expected = self.calls_in(&function.body, &spelled)?;
        let mut body = Body {
            test,
            text: &text,
            spelled: &spelled,
            only_compares: only_compares(&function.body, self.owner, &spelled),
            compared: compared(&function.body),
            calls: 0,
        };
        let mut rows = rows(test, MAX_CALLS + 1);
        if rows.is_empty() || rows.len() > MAX_CALLS {
            return None;
        }
        if !body.only_compares {
            rows.iter_mut()
                .for_each(|row| row.retain(|_, value| !holds_container(value)));
        }
        let (seen, given) = (self.seen.len(), self.given.len());
        let whole = rows.clone();
        self.differs = None;
        if self.block(&function.body, &mut body, &mut rows).is_some() {
            return (body.calls == expected).then_some(());
        }
        // One call has two answers. The test may still not look at what differs.
        let differs = self.differs.take()?;
        self.seen.truncate(seen);
        self.given.truncate(given);
        let read = passes_on_both(
            test,
            &text,
            &function.body,
            &whole,
            [self.old, self.new].map(|module| spelled.subject(self.owner, module)),
            self.owner,
        )?;
        self.read.extend(read);
        self.unread.get_or_insert(differs);
        Some(())
    }

    /// How many owner calls the statements spell. `None` where one may run
    /// with names this reading does not follow, or where identity is asked.
    fn calls_in(&self, body: &[Stmt], spelled: &Spellings) -> Option<usize> {
        let singleton = |side: &Expr| {
            matches!(side, Expr::Constant(constant)
                if matches!(constant.value, Constant::None | Constant::Bool(_)))
        };
        let mut calls = 0;
        let mut followed = true;
        visit_exprs_in_statements(body, &mut |part| match part {
            Expr::Call(call) => {
                calls += usize::from(self.names_owner(call, spelled));
                followed &= match call.func.as_ref() {
                    Expr::Name(name) => name.id.as_str() != "id",
                    Expr::Attribute(method) => {
                        !matches!(method.attr.as_str(), "assertIs" | "assertIsNot")
                    }
                    _ => true,
                };
            }
            Expr::Compare(compare) => {
                let mut left = compare.left.as_ref();
                for (op, right) in compare.ops.iter().zip(&compare.comparators) {
                    followed &= !matches!(op, ast::CmpOp::Is | ast::CmpOp::IsNot)
                        || singleton(left)
                        || singleton(right);
                    left = right;
                }
            }
            Expr::Lambda(_)
            | Expr::ListComp(_)
            | Expr::SetComp(_)
            | Expr::DictComp(_)
            | Expr::GeneratorExp(_) => walk_expr(part, &mut |inner| {
                followed &= !matches!(inner, Expr::Call(call) if self.names_owner(call, spelled));
            }),
            _ => {}
        });
        followed.then_some(calls)
    }

    /// Whether the call may run the owner, through any receiver.
    fn names_owner(&self, call: &ast::ExprCall, spelled: &Spellings) -> bool {
        match call.func.as_ref() {
            Expr::Name(name) => {
                name.id.as_str() == self.owner.name
                    || spelled.names.iter().any(|known| known == name.id.as_str())
            }
            Expr::Attribute(method) => method.attr.as_str() == self.owner.name,
            _ => false,
        }
    }

    /// Reads a block for every set of names in `rows`.
    fn block(&mut self, body: &[Stmt], within: &mut Body<'_>, rows: &mut Vec<Names>) -> Option<()> {
        for statement in body {
            match statement {
                Stmt::For(each) => {
                    self.calls(&each.iter, within, rows)?;
                    // A later pass sees what an earlier one bound.
                    forget(&each.body, rows)?;
                    let mut passes = Vec::new();
                    for row in rows.iter() {
                        let items = match self.value(&each.iter, row) {
                            Some(Value::List(items) | Value::Tuple(items)) => items,
                            _ => {
                                passes.clear();
                                break;
                            }
                        };
                        for item in items {
                            let mut row = row.clone();
                            if holds_container(&item) && !within.only_compares {
                                return None;
                            }
                            bind(&each.target, item, &mut row)?;
                            passes.push(row);
                        }
                    }
                    if passes.is_empty() {
                        // Values that are not read: a call that needs one of
                        // them is not read either.
                        passes.clone_from(rows);
                        forget_target(&each.target, &mut passes);
                    }
                    if passes.len() > MAX_CALLS {
                        return None;
                    }
                    self.block(&each.body, within, &mut passes)?;
                    forget_target(&each.target, rows);
                    self.block(&each.orelse, within, rows)?;
                }
                Stmt::With(with) => {
                    for item in &with.items {
                        self.calls(&item.context_expr, within, rows)?;
                        if let Some(target) = &item.optional_vars {
                            forget_target(target, rows);
                        }
                    }
                    self.block(&with.body, within, rows)?;
                }
                Stmt::If(branch) => {
                    self.calls(&branch.test, within, rows)?;
                    for body in [&branch.body, &branch.orelse] {
                        self.block(body, within, &mut rows.clone())?;
                    }
                    forget(&branch.body, rows)?;
                    forget(&branch.orelse, rows)?;
                }
                Stmt::Assign(assign) => {
                    self.calls(&assign.value, within, rows)?;
                    for row in rows.iter_mut() {
                        let value = self
                            .value(&assign.value, row)
                            .filter(|value| within.only_compares || !holds_container(value));
                        for target in &assign.targets {
                            forget_target(target, std::slice::from_mut(row));
                            if let Some(value) = &value {
                                // A target it cannot bind stays unread.
                                let _bound = bind(target, value.clone(), row);
                            }
                        }
                    }
                }
                Stmt::Assert(assertion) => {
                    self.calls(&assertion.test, within, rows)?;
                    if let Some(message) = &assertion.msg {
                        self.calls(message, within, rows)?;
                    }
                }
                Stmt::Expr(expression) => self.calls(&expression.value, within, rows)?,
                Stmt::Pass(_) => {}
                // The count of read calls refuses a test whose owner calls
                // stand in a statement that is not followed.
                other => forget(std::slice::from_ref(other), rows)?,
            }
        }
        Some(())
    }

    /// The value of a test's own expression, without the owner.
    fn value(&mut self, expression: &Expr, names: &Names) -> Option<Value> {
        let nothing = Module::read("", &[]);
        let mut run = Run::new(&nothing, None);
        let value = run.value(expression, names)?;
        self.read.extend(run.read);
        Some(value)
    }

    /// Runs every owner call in `expression` on both versions, once per row.
    fn calls(&mut self, expression: &Expr, within: &mut Body<'_>, rows: &[Names]) -> Option<()> {
        let mut found = Vec::new();
        walk_expr(expression, &mut |part| {
            if let Expr::Call(call) = part
                && self.names_owner(call, within.spelled)
            {
                found.push(call.clone());
            }
        });
        for call in &found {
            within.calls += 1;
            for row in rows {
                if self.seen.len() >= MAX_CALLS {
                    return None;
                }
                self.call(call, within, row)?;
            }
        }
        Some(())
    }

    /// `None` when the call has two answers or none that is read.
    fn call(&mut self, call: &ast::ExprCall, within: &Body<'_>, row: &Names) -> Option<()> {
        let (old, new) = (
            within.spelled.subject(self.owner, self.old),
            within.spelled.subject(self.owner, self.new),
        );
        if !old.is_called(call, row) {
            return None;
        }
        let positional = call
            .args
            .iter()
            .map(|argument| self.value(argument, row))
            .collect::<Option<Vec<_>>>()?;
        let keywords = call
            .keywords
            .iter()
            .map(|keyword| {
                Some((
                    keyword.arg.as_ref()?.to_string(),
                    self.value(&keyword.value, row)?,
                ))
            })
            .collect::<Option<Vec<_>>>()?;
        let mut answer = |subject: Subject<'_, '_>| {
            let (value, read) = subject.answer(positional.clone(), keywords.clone())?;
            self.read.extend(read);
            Some(value)
        };
        let (old, new) = (answer(old)?, answer(new)?);
        let at = usize::from(call.range().start());
        let alike = if within.compared.contains(&at) {
            // `2` and `2.0` are one value to `==`, and so are two lists.
            old.equals(&new)?
        } else {
            // One version may give a list the caller holds, the other a copy.
            same(&old, &new) && (within.only_compares || !holds_container(&new))
        };
        let line = within.text.get(..at)?.matches('\n').count() + within.test.line;
        let written = within.text.get(at..usize::from(call.range().end()))?;
        let text = written.split_whitespace().collect::<Vec<_>>().join(" ");
        let given = positional
            .iter()
            .map(Value::repr)
            .chain(
                keywords
                    .iter()
                    .map(|(name, value)| value.repr().map(|value| format!("{name}={value}"))),
            )
            .collect::<Option<Vec<_>>>()
            .map_or_else(
                || text.clone(),
                |given| format!("{}({})", self.owner.name, given.join(", ")),
            );
        if !alike {
            let shown = |value: &Value| value.repr().filter(|text| text.len() <= SHOWN);
            self.differs = shown(&old)
                .zip(shown(&new))
                .filter(|_| given.len() <= SHOWN && old.equals(&new) == Some(false))
                .map(|(old, new)| Unread {
                    call: given,
                    old,
                    new,
                });
            return None;
        }
        self.given.push((positional, keywords));
        self.seen.push(ValueFact {
            file: Some(within.test.file.clone()),
            line,
            text,
            value: match new.repr() {
                Some(value) => format!("{given} == {value}"),
                None => given,
            },
            context: ValueContext::FunctionArgument,
        });
        Some(())
    }
}

/// The same value of the same type. `2 == 2.0` in Python, yet a test can tell
/// them apart.
fn same(left: &Value, right: &Value) -> bool {
    let all = |left: &[Value], right: &[Value]| {
        left.len() == right.len()
            && left
                .iter()
                .zip(right)
                .all(|(left, right)| same(left, right))
    };
    match (left, right) {
        (Value::None, Value::None) => true,
        (Value::Bool(left), Value::Bool(right)) => left == right,
        (Value::Int(left), Value::Int(right)) => left == right,
        (Value::Float(left), Value::Float(right)) => left.to_bits() == right.to_bits(),
        (Value::Str(left), Value::Str(right)) => left == right,
        (Value::List(left), Value::List(right)) | (Value::Tuple(left), Value::Tuple(right)) => {
            all(left, right)
        }
        (Value::Dict(left), Value::Dict(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right)
                    .all(|(left, right)| same(&left.0, &right.0) && same(&left.1, &right.1))
        }
        _ => false,
    }
}

/// Whether the value is or holds something a test could change.
fn holds_container(value: &Value) -> bool {
    match value {
        Value::List(_) | Value::Dict(_) => true,
        Value::Tuple(items) => items.iter().any(holds_container),
        _ => false,
    }
}

/// Whether the statements only assert, and call nothing on the way that could
/// change a list: the owner, `assertEqual` and its kind, and reading
/// built-ins.
fn only_compares(body: &[Stmt], owner: &PythonOwner, spelled: &Spellings) -> bool {
    let plain = body.iter().all(|statement| match statement {
        Stmt::Assert(_) | Stmt::Pass(_) => true,
        Stmt::Expr(expression) => match expression.value.as_ref() {
            Expr::Constant(_) => true,
            Expr::Call(call) => asserts(call),
            _ => false,
        },
        _ => false,
    });
    let mut reads = true;
    visit_exprs_in_statements(body, &mut |part| {
        if let Expr::Call(call) = part {
            reads &= asserts(call)
                || match call.func.as_ref() {
                    Expr::Name(name) => {
                        let name = name.id.as_str();
                        spelled.names.iter().any(|known| known == name)
                            || matches!(
                                name,
                                "len"
                                    | "str"
                                    | "repr"
                                    | "sorted"
                                    | "list"
                                    | "tuple"
                                    | "set"
                                    | "dict"
                                    | "sum"
                                    | "min"
                                    | "max"
                                    | "any"
                                    | "all"
                                    | "isinstance"
                                    | "type"
                                    | "bool"
                                    | "int"
                                    | "float"
                            )
                    }
                    Expr::Attribute(method) => method.attr.as_str() == owner.name,
                    _ => false,
                };
        }
    });
    plain && reads
}

/// Where the calls start that stand alone on one side of an `==`, a `!=` or an
/// `assertEqual`.
fn compared(body: &[Stmt]) -> BTreeSet<usize> {
    let mut starts = BTreeSet::new();
    let mut side = |side: &Expr| {
        if let Expr::Call(call) = side {
            starts.insert(usize::from(call.range().start()));
        }
    };
    visit_exprs_in_statements(body, &mut |part| match part {
        Expr::Compare(compare)
            if matches!(compare.ops.as_slice(), [ast::CmpOp::Eq | ast::CmpOp::NotEq]) =>
        {
            side(&compare.left);
            compare.comparators.iter().for_each(&mut side);
        }
        Expr::Call(call)
            if asserts(call)
                && matches!(call.func.as_ref(), Expr::Attribute(method)
                    if matches!(method.attr.as_str(), "assertEqual" | "assertNotEqual")) =>
        {
            call.args.iter().take(2).for_each(&mut side);
        }
        _ => {}
    });
    starts
}

/// `self.assertEqual(...)` and its kind.
fn asserts(call: &ast::ExprCall) -> bool {
    matches!(call.func.as_ref(), Expr::Attribute(method)
        if method.attr.as_str().starts_with("assert")
            && matches!(method.value.as_ref(), Expr::Name(name) if name.id.as_str() == "self"))
}

/// Drops the names the statements bind.
fn forget(body: &[Stmt], rows: &mut [Names]) -> Option<()> {
    let bound = body_bound_names(body)?;
    for row in rows {
        row.retain(|name, _| !bound.contains(name));
    }
    Some(())
}

/// Drops the names `target` spells.
fn forget_target(target: &Expr, rows: &mut [Names]) {
    walk_expr(target, &mut |part| {
        if let Expr::Name(name) = part {
            for row in rows.iter_mut() {
                row.remove(name.id.as_str());
            }
        }
    });
}

#[cfg(test)]
mod tests;
