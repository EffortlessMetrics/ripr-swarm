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
//! Where a call has two answers, or stands in a comprehension, the whole check
//! is run instead: `assert {"a": f(3), "b": 1}["b"] == 1` reads a value beside
//! the changed one and passes on both lines (#23177).
//!
//! It also needs an input that does tell the versions apart. `a * b` made
//! `b * a` has none: there is nothing for a test to notice, and an exact
//! assertion on the result keeps its credit.

use super::super::boundary::integer_equivalent_rewrite;
use super::super::constant_arithmetic::{RunOwnersAndTests, rows_show_every_call};
use super::super::module_constants::{body_bound_names, visit_exprs_in_statements};
use super::super::module_parse::parse_module_shared;
use super::super::owner_result_field::dedent;
use super::super::related_tests::PythonRelatedCandidate;
use super::super::term_activation::PythonTermEvidence;
use super::super::{PythonOwner, PythonTest};
use super::telling_input::{Arguments, telling_input};
use super::witness::{Spellings, Subject, may_replace, rows, spellings, with_versions};
use super::{Answer, BTreeSet, Module, Names, Run, Value, WitnessSite, bind, walk_expr};
use crate::domain::ValueContext;
use crate::value_origins::LocatedValueFact as ValueFact;
use rustpython_parser::ast::{self, Constant, Expr, Mod, Ranged, Stmt};

/// Calls run per finding. A test with more keeps the credit.
const MAX_CALLS: usize = 256;
/// The longest value a message shows.
const SHOWN: usize = 60;

/// The evidence that no related call tells the old line from the new one, and
/// that another input would.
pub(in super::super) fn equal_answers(
    owner: &PythonOwner,
    site: WitnessSite<'_>,
    candidates: &[PythonRelatedCandidate<'_>],
    run: RunOwnersAndTests<'_>,
) -> Option<PythonTermEvidence> {
    let (owners, all_tests) = run;
    let tests: Vec<&PythonTest> = all_tests
        .iter()
        .filter(|test| {
            candidates
                .iter()
                .any(|candidate| candidate.test.file == test.file)
        })
        .collect();
    let new_line = site.source.lines().nth(site.line.checked_sub(1)?)?;
    // `x >= 3` made `x > 2`: the boundary rule asks for the bound to be pinned.
    if integer_equivalent_rewrite(new_line, site.old_line_text) {
        return None;
    }
    let (seen, raises, whole, telling) = with_versions(owner, site, |old, new| {
        let calls = tests.iter().map(|test| (*test, owner));
        let Alike {
            seen,
            given,
            raises,
            whole,
        } = answers_alike(owner, (old, new), calls, owners)?;
        let telling = telling_input(owner, (old, new), &given, &[site.old_line_text, new_line])?;
        Some((seen, raises, whole, telling))
    })?;
    // The calls read are all there are.
    if !rows_show_every_call(owner, Some(site.source), candidates, run) {
        return None;
    }
    let shown = seen
        .iter()
        .find(|fact| fact.value.len() <= SHOWN)
        .map(|fact| format!(" (`{}` with both)", fact.value))
        .unwrap_or_default();
    let same = if whole {
        "stands in a check that comes out the same"
    } else if raises {
        "ends the same way"
    } else {
        "returns the same value"
    };
    let mut observed_values = seen;
    crate::analysis::classify::sort_value_facts(&mut observed_values);
    observed_values.dedup();
    Some(PythonTermEvidence {
        discriminator: telling.input,
        observed_values,
        reason: format!(
            "every related call {same} with the old line and with the new one{shown}; {}",
            telling.results
        ),
        infection: format!(
            "Related tests reach the changed line, but every related call {same} with the old line and with the new one."
        ),
    })
}

/// Whether each call the tests make of a function that only hands its
/// arguments on to `owner` (#21491) can be run and gets one answer from both
/// versions. Such calls tell nothing about the changed line.
pub(in super::super) fn forwarded_answers_alike(
    owner: &PythonOwner,
    site: WitnessSite<'_>,
    forwarded: &[PythonRelatedCandidate<'_>],
    owners: &[PythonOwner],
) -> bool {
    with_versions(owner, site, |old, new| {
        let calls = forwarded
            .iter()
            .filter_map(|candidate| Some((candidate.test, candidate.forwarder?.owner)));
        answers_alike(owner, (old, new), calls, owners)
    })
    .is_some()
}

/// The calls each test makes of the function beside it, which runs `owner`
/// with its arguments, when every one gets one answer from both versions.
fn answers_alike<'t>(
    owner: &PythonOwner,
    (old, new): (&Module<'_>, &Module<'_>),
    calls: impl Iterator<Item = (&'t PythonTest, &'t PythonOwner)> + Clone,
    owners: &[PythonOwner],
) -> Option<Alike> {
    let mut reader = Reader {
        owner,
        called: owner,
        old,
        new,
        read: BTreeSet::new(),
        seen: Vec::new(),
        given: Vec::new(),
        raises: false,
        whole: false,
    };
    for (test, called) in calls.clone() {
        reader.called = called;
        reader.test(test)?;
    }
    // Another test, or another module (`demo.LIMIT = 3`), may give a name
    // the runs read another value.
    let module = owners
        .iter()
        .find(|module| module.is_module_owner() && module.file == owner.file)?;
    let replaced = |name: &String| {
        module.foreign_writes.may_rebind(name, &owner.file)
            || calls.clone().any(|(test, _)| may_replace(test, name))
    };
    if reader.seen.is_empty() || reader.read.iter().any(replaced) {
        return None;
    }
    Some(Alike {
        seen: reader.seen,
        given: reader.given,
        raises: reader.raises,
        whole: reader.whole,
    })
}

/// Calls that end alike in both versions.
struct Alike {
    seen: Vec<ValueFact>,
    /// The arguments of each call.
    given: Vec<Arguments>,
    /// Whether one of them raises.
    raises: bool,
    /// Whether a check was run whole: a call in it may have two answers.
    whole: bool,
}

struct Reader<'r, 'a> {
    owner: &'r PythonOwner,
    /// The function the tests call: the owner, or one that hands its
    /// arguments on to it.
    called: &'r PythonOwner,
    old: &'r Module<'a>,
    new: &'r Module<'a>,
    /// The names of either module, and of the tests, the runs read.
    read: BTreeSet<String>,
    seen: Vec<ValueFact>,
    /// The arguments of each call.
    given: Vec<Arguments>,
    raises: bool,
    whole: bool,
}

/// One test whose body is read statement by statement.
struct Body<'b> {
    test: &'b PythonTest,
    text: &'b str,
    spelled: &'b Spellings,
    /// Nothing in the body could change a list or tell it from its copy.
    only_compares: bool,
    /// Lists the test only loops over, which stay as they were written.
    looped: BTreeSet<String>,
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
        if !named(&self.called.name)
            && !test
                .imports
                .iter()
                .any(|import| import.imported == self.called.name && named(&import.alias))
        {
            return Some(());
        }
        let spelled = spellings(self.called, test)?;
        let parsed = parse_module_shared(&test.file, &text).ok()?;
        let Mod::Module(module) = parsed.as_ref() else {
            return None;
        };
        let [Stmt::FunctionDef(function)] = module.body.as_slice() else {
            return None;
        };
        let statements = &super::super::unrun_functions::run_statements(&function.body);
        let bound = body_bound_names(statements)?;
        if bound
            .iter()
            .any(|name| spelled.names.contains(name) || spelled.modules.contains(name))
        {
            return None;
        }
        let expected = self.calls_in(statements, &spelled)?;
        let mut body = Body {
            test,
            text: &text,
            spelled: &spelled,
            looped: looped(statements),
            only_compares: only_compares(statements, self.called, &spelled),
            compared: compared(statements),
            calls: 0,
        };
        let mut rows = rows(test, MAX_CALLS + 1);
        if rows.is_empty() || rows.len() > MAX_CALLS {
            return None;
        }
        if !body.only_compares {
            rows.iter_mut()
                .for_each(|row| row.retain(|_, value| !value.holds_container()));
        }
        self.block(statements, &mut body, &mut rows)?;
        (body.calls == expected).then_some(())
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
            Expr::Lambda(_) => walk_expr(part, &mut |inner| {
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
                name.id.as_str() == self.called.name
                    || spelled.names.iter().any(|known| known == name.id.as_str())
            }
            Expr::Attribute(method) => method.attr.as_str() == self.called.name,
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
                            if item.holds_container() && !within.only_compares {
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
                    let kept = within.only_compares
                        || matches!(assign.targets.as_slice(), [Expr::Name(name)]
                            if within.looped.contains(name.id.as_str()));
                    for row in rows.iter_mut() {
                        let value = self
                            .value(&assign.value, row)
                            .filter(|value| kept || !value.holds_container());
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
                    self.check(&assertion.test, &assertion.test, within, rows)?;
                    if let Some(message) = &assertion.msg {
                        self.calls(message, within, rows)?;
                    }
                }
                Stmt::Expr(expression) => match asserted(&expression.value) {
                    Some(check) => self.check(&expression.value, &check, within, rows)?,
                    None => self.calls(&expression.value, within, rows)?,
                },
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
        let mut run = Run::new(&nothing);
        let value = run.value(expression, names)?;
        self.read.extend(run.read);
        Some(value)
    }

    /// Reads the calls of one assertion, or else runs all of `check`, the
    /// condition it asks for, on both versions.
    fn check(
        &mut self,
        spelled: &Expr,
        check: &Expr,
        within: &mut Body<'_>,
        rows: &[Names],
    ) -> Option<()> {
        let before = (self.seen.len(), self.given.len(), within.calls, self.raises);
        if self.calls(spelled, within, rows).is_some() {
            return Some(());
        }
        self.seen.truncate(before.0);
        self.given.truncate(before.1);
        (within.calls, self.raises) = (before.2, before.3);
        // A forwarder's calls bind under its own names.
        if self.called.qualified_name != self.owner.qualified_name {
            return None;
        }
        for row in rows {
            let old = self.outcome(check, within, row, self.old)?;
            let new = self.outcome(check, within, row, self.new)?;
            // A check that fails on both was read wrongly, or is broken.
            if !old.0 || !new.0 {
                return None;
            }
            for ((positional, keywords), answer) in new.1 {
                if self.seen.len() >= MAX_CALLS {
                    return None;
                }
                let line = within.text.get(..usize::from(check.range().start()))?;
                let given = positional
                    .iter()
                    .map(Value::repr)
                    .chain(
                        keywords
                            .iter()
                            .map(|(name, value)| Some(format!("{name}={}", value.repr()?))),
                    )
                    .collect::<Option<Vec<_>>>()?;
                let text = format!("{}({})", self.owner.name, given.join(", "));
                self.seen.push(ValueFact {
                    file: Some(within.test.file.clone()),
                    line: line.matches('\n').count() + within.test.line,
                    value: format!("{text} == {}", answer.repr()?),
                    text,
                    context: ValueContext::FunctionArgument,
                });
                self.given.push((positional, keywords));
            }
        }
        let mut calls = 0;
        walk_expr(spelled, &mut |part| {
            calls += usize::from(
                matches!(part, Expr::Call(call) if self.names_owner(call, within.spelled)),
            );
        });
        within.calls += calls;
        self.whole = true;
        Some(())
    }

    /// Whether a check holds on one version, and the owner calls it makes.
    fn outcome(
        &mut self,
        check: &Expr,
        within: &Body<'_>,
        row: &Names,
        version: &Module<'_>,
    ) -> Option<(bool, Vec<(Arguments, Answer)>)> {
        let nothing = Module::read("", &[]);
        let mut run = Run::new(&nothing);
        run.subject = Some(within.spelled.subject(self.owner, version));
        let holds = run.value(check, row)?.truth();
        self.read.extend(run.read);
        Some((holds, run.asked))
    }

    /// Runs every owner call in `expression` on both versions, once per row.
    fn calls(&mut self, expression: &Expr, within: &mut Body<'_>, rows: &[Names]) -> Option<()> {
        let mut found = Vec::new();
        let mut followed = true;
        walk_expr(expression, &mut |part| {
            // A call there is given the names of the comprehension.
            if matches!(
                part,
                Expr::ListComp(_) | Expr::SetComp(_) | Expr::DictComp(_) | Expr::GeneratorExp(_)
            ) {
                walk_expr(part, &mut |inner| {
                    followed &= !matches!(inner, Expr::Call(call)
                        if self.names_owner(call, within.spelled));
                });
            }
            if let Expr::Call(call) = part
                && self.names_owner(call, within.spelled)
            {
                found.push(call.clone());
            }
        });
        if !followed {
            return None;
        }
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
        if !within
            .spelled
            .subject(self.called, self.old)
            .is_called(call, row)
        {
            return None;
        }
        let mut positional = Vec::new();
        for argument in &call.args {
            // `f(*args)` with a table's row passes the values of the row.
            let Expr::Starred(spread) = argument else {
                positional.push(self.value(argument, row)?);
                continue;
            };
            let (Value::List(items) | Value::Tuple(items)) = self.value(&spread.value, row)? else {
                return None;
            };
            positional.extend(items);
        }
        let mut keywords = Vec::new();
        for keyword in &call.keywords {
            let value = self.value(&keyword.value, row)?;
            if let Some(name) = &keyword.arg {
                keywords.push((name.to_string(), value));
                continue;
            }
            let Value::Dict(entries) = value else {
                return None;
            };
            for (name, value) in entries {
                let Value::Str(name) = name else {
                    return None;
                };
                keywords.push((name, value));
            }
        }
        // A forwarder may name the parameters it hands on otherwise.
        for (name, _) in &mut keywords {
            let at = |parameter: &super::super::PythonParameter| parameter.name == *name;
            if let Some(at) = self.called.parameters.iter().position(at) {
                name.clone_from(&self.owner.parameters.get(at)?.name);
            }
        }
        let mut answer = |subject: Subject<'_, '_>| {
            let (value, read) = subject.answer(positional.clone(), keywords.clone())?;
            self.read.extend(read);
            Some(value)
        };
        let (old, new) = (answer(old)?, answer(new)?);
        let at = usize::from(call.range().start());
        let alike = if within.compared.contains(&at) {
            // `2` and `2.0` are one value to `==`, and so are two lists.
            old.alike(&new, |old, new| old.equals(new) == Some(true))
        } else {
            // One version may give a list the caller holds, the other a copy.
            old.alike(&new, same) && (within.only_compares || !new.holds_container())
        };
        if !alike {
            return None;
        }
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
        self.given.push((positional, keywords));
        self.raises |= matches!(new, Answer::Raised(_));
        self.seen.push(ValueFact {
            file: Some(within.test.file.clone()),
            line,
            text,
            value: match (&new, new.repr()) {
                (Answer::Returned(_), Some(value)) => format!("{given} == {value}"),
                (Answer::Raised(_), Some(raised)) => format!("{given} raises {raised}"),
                (_, None) => given,
            },
            context: ValueContext::FunctionArgument,
        });
        Some(())
    }
}

/// The names a test binds and then only loops over, in a `for` statement or a
/// comprehension.
fn looped(body: &[Stmt]) -> BTreeSet<String> {
    let mut uses: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    let mut loops = Vec::new();
    visit_exprs_in_statements(body, &mut |part| {
        let generators = match part {
            Expr::Name(name) if matches!(name.ctx, ast::ExprContext::Load) => {
                *uses.entry(name.id.to_string()).or_default() += 1;
                return;
            }
            Expr::ListComp(each) => &each.generators,
            Expr::SetComp(each) => &each.generators,
            Expr::DictComp(each) => &each.generators,
            Expr::GeneratorExp(each) => &each.generators,
            _ => return,
        };
        loops.extend(generators.iter().map(|each| each.iter.clone()));
    });
    loops.extend(body.iter().filter_map(|statement| match statement {
        Stmt::For(each) => Some(each.iter.as_ref().clone()),
        _ => None,
    }));
    for each in &loops {
        if let Expr::Name(name) = each
            && let Some(count) = uses.get_mut(name.id.as_str())
        {
            *count = count.saturating_sub(1);
        }
    }
    uses.into_iter()
        .filter(|(_, others)| *others == 0)
        .map(|(name, _)| name)
        .collect()
}

/// The condition that `self.assertEqual(a, b)` and its kind ask for.
fn asserted(expression: &Expr) -> Option<Expr> {
    let Expr::Call(call) = expression else {
        return None;
    };
    let Expr::Attribute(method) = call.func.as_ref() else {
        return None;
    };
    if !asserts(call) {
        return None;
    }
    let compare = |op: ast::CmpOp, left: &Expr, right: &Expr| {
        Some(Expr::Compare(ast::ExprCompare {
            range: call.range,
            left: Box::new(left.clone()),
            ops: vec![op],
            comparators: vec![right.clone()],
        }))
    };
    match (method.attr.as_str(), call.args.as_slice()) {
        ("assertEqual", [left, right, ..]) => compare(ast::CmpOp::Eq, left, right),
        ("assertNotEqual", [left, right, ..]) => compare(ast::CmpOp::NotEq, left, right),
        ("assertIn", [left, right, ..]) => compare(ast::CmpOp::In, left, right),
        ("assertNotIn", [left, right, ..]) => compare(ast::CmpOp::NotIn, left, right),
        ("assertTrue" | "assertFalse", [condition, ..]) => Some(condition.clone()),
        _ => None,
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
