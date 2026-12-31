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
//! cannot read, or one call with two answers leaves the credit as it is. Two
//! answers that the test cannot tell apart count as one (`unread.rs`, #23542).
//!
//! It also needs an input that does tell the versions apart, or that no call
//! came to the changed line. `a * b` made `b * a` has none: there is nothing
//! for a test to notice, and an exact assertion on the result keeps its credit.

use super::super::constant_arithmetic::method_paths_enumerated;

use super::super::boundary::integer_equivalent_rewrite;
use super::super::constant_arithmetic::{RunOwnersAndTests, owner_paths_enumerated};
use super::super::forwarder_rows::fixed_arguments;
use super::super::module_constants::{body_bound_names, visit_exprs_in_statements};
use super::super::module_parse::parse_module_shared;
use super::super::owner_result_field::dedent;
use super::super::related_tests::PythonRelatedCandidate;
use super::super::term_activation::PythonTermEvidence;
use super::super::{PythonOwner, PythonTest};
use super::methods::{Arguments, Given, Subject};
use super::telling_input::telling_input;
use super::witness::{Spellings, may_replace, rows, spellings, with_versions};
use super::{Answer, BTreeMap, BTreeSet, Module, Names, Run, Value, WitnessSite, bind, walk_expr};
use crate::domain::ValueContext;
use crate::value_origins::LocatedValueFact as ValueFact;
use rustpython_parser::ast::{self, Constant, Expr, Mod, Ranged, Stmt};
use rustpython_parser::{Mode, parse};

mod unread;

use unread::{ApartCall, Reads, bound_and_unread};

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
    let (seen, raises, telling, idle, apart) = with_versions(owner, site, |old, new| {
        let calls = tests.iter().map(|test| (*test, owner));
        let Alike {
            seen,
            given,
            raises,
            apart,
        } = answers_alike(owner, (old, new), calls, owners)?;
        // The line of a parameter's default stands in no statement.
        let in_body = |module: &Module<'_>| {
            module.changed(owner).is_some_and(|function| {
                function.body.first().is_some_and(|first| {
                    usize::from(first.range().start()) <= module.changed_line.start
                })
            })
        };
        let idle = [old, new]
            .iter()
            .all(|module| in_body(module) && !module.ran_change.get());
        if !apart.is_empty() {
            return Some((seen, raises, None, false, apart));
        }
        let telling = telling_input(owner, (old, new), &given, &[site.old_line_text, new_line]);
        // Without an input that tells the versions apart, the edit may change
        // no result, unless no call came to it.
        let shown = match telling {
            Some(telling) => telling.shown,
            None if idle => None,
            None => return None,
        };
        Some((seen, raises, shown, idle, apart))
    })?;
    // The calls read are all there are.
    let enumerated = if owner.class_path.is_empty() {
        owner_paths_enumerated(owner, Some(site.source), candidates, run)
    } else {
        method_paths_enumerated(owner, Some(site.source), candidates, run)
    };
    if !enumerated {
        return None;
    }
    let shown = seen
        .iter()
        .find(|fact| fact.value.len() <= SHOWN)
        .map(|fact| format!(" (`{}` with both)", fact.value))
        .unwrap_or_default();
    let same = if raises {
        "ends the same way"
    } else {
        "returns the same value"
    };
    let mut observed_values = seen;
    crate::analysis::classify::sort_value_facts(&mut observed_values);
    observed_values.dedup();
    let (discriminator, next) = match telling {
        Some((input, results)) => (Some(input), format!("; {results}")),
        None => (None, String::new()),
    };
    if let Some(call) = apart
        .iter()
        .find(|call| call.shown.is_some())
        .or(apart.first())
    {
        // `assert sorted(f(3)) == [1, 3]` may be the only check (#23593).
        let alike = (!observed_values.is_empty())
            .then(|| format!("{same} with the old line and with the new one{shown}"));
        return Some(call.evidence(owner, alike.as_deref(), observed_values));
    }
    let (reason, infection) = if idle {
        (
            format!(
                "no related call runs the changed line, so each {same} with the old line and with the new one"
            ),
            "Related tests call the changed function, but no call runs the changed line."
                .to_string(),
        )
    } else {
        let alike = format!("every related call {same} with the old line and with the new one");
        let infection = format!("Related tests reach the changed line, but {alike}.");
        (alike, infection)
    };
    Some(PythonTermEvidence {
        discriminator,
        observed_values,
        reason: format!("{reason}{shown}{next}"),
        infection,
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
        apart: Vec::new(),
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
    if reader.seen.is_empty() && reader.apart.is_empty() || reader.read.iter().any(replaced) {
        return None;
    }
    Some(Alike {
        seen: reader.seen,
        given: reader.given,
        raises: reader.raises,
        apart: reader.apart,
    })
}

/// Calls that end alike in both versions.
struct Alike {
    seen: Vec<ValueFact>,
    /// The arguments of each call.
    given: Vec<Given>,
    /// Whether one of them raises.
    raises: bool,
    /// The other calls, whose two answers no test tells apart.
    apart: Vec<ApartCall>,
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
    given: Vec<Given>,
    raises: bool,
    apart: Vec<ApartCall>,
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
    /// The constructions behind the locals that hold a method's object.
    objects: BTreeMap<String, ast::ExprCall>,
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
        let statements = match module.body.as_slice() {
            [Stmt::FunctionDef(function)] => &function.body,
            [Stmt::AsyncFunctionDef(function)] => &function.body,
            _ => return None,
        };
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
            only_compares: only_compares(statements, self.called, &spelled),
            compared: compared(statements),
            objects: self.objects(statements, &bound, &spelled)?,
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
                name.id.as_str() == self.called.name
                    || self.owner.class_path.is_empty()
                        && spelled.names.iter().any(|known| known == name.id.as_str())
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
                    self.calls(&each.iter, Reads::All, within, rows)?;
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
                        self.calls(&item.context_expr, Reads::All, within, rows)?;
                        if let Some(target) = &item.optional_vars {
                            forget_target(target, rows);
                        }
                    }
                    self.block(&with.body, within, rows)?;
                }
                Stmt::If(branch) => {
                    self.calls(&branch.test, Reads::All, within, rows)?;
                    for body in [&branch.body, &branch.orelse] {
                        self.block(body, within, &mut rows.clone())?;
                    }
                    forget(&branch.body, rows)?;
                    forget(&branch.orelse, rows)?;
                }
                Stmt::Assign(assign) => {
                    let reads = match bound_and_unread(assign, within.text) {
                        true => Reads::Nothing(&assign.value),
                        false => Reads::All,
                    };
                    self.calls(&assign.value, reads, within, rows)?;
                    for row in rows.iter_mut() {
                        let value = self
                            .value(&assign.value, row)
                            .filter(|value| within.only_compares || !value.holds_container());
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
                    self.calls(&assertion.test, Reads::Truth(&assertion.test), within, rows)?;
                    if let Some(message) = &assertion.msg {
                        self.calls(message, Reads::Unread, within, rows)?;
                    }
                }
                Stmt::Expr(expression) => {
                    let reads = match expression.value.as_ref() {
                        Expr::Call(call) if asserts(call) => Reads::Assertion(call),
                        Expr::Call(call) if unread::prints(call, within.test, within.text) => {
                            Reads::Unread
                        }
                        value => Reads::Nothing(value),
                    };
                    self.calls(&expression.value, reads, within, rows)?;
                }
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

    /// Runs every owner call in `expression` on both versions, once per row.
    fn calls(
        &mut self,
        expression: &Expr,
        reads: Reads<'_>,
        within: &mut Body<'_>,
        rows: &[Names],
    ) -> Option<()> {
        let mut found = Vec::new();
        walk_expr(expression, &mut |part| {
            if let Expr::Call(call) = part
                && self.names_owner(call, within.spelled)
            {
                found.push(call.clone());
            }
        });
        let mut ran: Vec<Vec<Ran>> = rows.iter().map(|_| Vec::new()).collect();
        for call in &found {
            within.calls += 1;
            for (row, ran) in rows.iter().zip(&mut ran) {
                if self.seen.len() + self.apart.len() >= MAX_CALLS {
                    return None;
                }
                ran.push(self.call(call, within, row)?);
            }
        }
        for (row, ran) in rows.iter().zip(ran) {
            if ran.iter().any(|call| call.given.is_some()) {
                self.passes_with_both(&found, ran, reads, within, row)?;
            }
        }
        Some(())
    }

    /// Whether the test passes this expression with the answers `ran` of both
    /// versions, so that it cannot tell them apart (`unread.rs`).
    fn passes_with_both(
        &mut self,
        calls: &[ast::ExprCall],
        ran: Vec<Ran>,
        reads: Reads<'_>,
        within: &Body<'_>,
        row: &Names,
    ) -> Option<()> {
        if let Some(check) = reads.check(calls, within.text)? {
            for version in [|ran: &Ran| ran.old.clone(), |ran: &Ran| ran.new.clone()] {
                let mut names = row.clone();
                names.extend(
                    ran.iter()
                        .enumerate()
                        .map(|(at, ran)| (unread::result_name(at), version(ran))),
                );
                if !self.value(&check, &names)?.truth() {
                    return None;
                }
            }
        }
        for Ran { old, new, given } in ran {
            // `2` and `2.0`: no `==` asks which one it is.
            if let Some(given) = given
                && old.equals(&new) == Some(false)
            {
                let spelled = given.text(self.owner);
                self.apart.push(ApartCall::new(spelled, &old, &new));
            }
        }
        Some(())
    }

    /// The arguments of one call, in the names of `row`.
    fn arguments(&mut self, call: &ast::ExprCall, row: &Names) -> Option<Arguments> {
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
        Some((positional, keywords))
    }

    /// The locals `cart = Cart(1000)` that are bound once and used for nothing
    /// but calls of the changed method, whose arguments no later statement
    /// changes. `None` when the object may be reached another way.
    fn objects(
        &self,
        body: &[Stmt],
        bound: &[String],
        spelled: &Spellings,
    ) -> Option<BTreeMap<String, ast::ExprCall>> {
        let mut objects = BTreeMap::new();
        if self.owner.class_path.is_empty() {
            return Some(objects);
        }
        let times = |name: &str| bound.iter().filter(|known| *known == name).count();
        let subject = spelled.subject(self.called);
        let mut settled: BTreeSet<&str> = BTreeSet::new();
        for statement in body {
            let Stmt::Assign(assign) = statement else {
                continue;
            };
            let [Expr::Name(target)] = assign.targets.as_slice() else {
                continue;
            };
            let target = target.id.as_str();
            if let Expr::Call(built) = assign.value.as_ref()
                && subject.is_called(built, &Names::new())
            {
                let mut fixed = times(target) == 1;
                walk_expr(&assign.value, &mut |part| {
                    if let Expr::Name(name) = part {
                        let name = name.id.as_str();
                        fixed &= times(name) == 0 || times(name) == 1 && settled.contains(name);
                    }
                });
                if fixed {
                    objects.insert(target.to_string(), built.clone());
                }
            }
            settled.insert(target);
        }
        let mut mentions: BTreeMap<String, usize> = BTreeMap::new();
        let mut calls: BTreeMap<String, usize> = BTreeMap::new();
        visit_exprs_in_statements(body, &mut |part| {
            let count = |of: &Expr, counts: &mut BTreeMap<String, usize>| {
                if let Expr::Name(name) = of
                    && objects.contains_key(name.id.as_str())
                {
                    *counts.entry(name.id.to_string()).or_default() += 1;
                }
            };
            count(part, &mut mentions);
            if let Expr::Call(call) = part
                && let Expr::Attribute(method) = call.func.as_ref()
                && method.attr.as_str() == self.owner.name
            {
                count(&method.value, &mut calls);
            }
        });
        // One mention is the assignment.
        let only_calls = mentions
            .iter()
            .all(|(name, times)| *times == calls.get(name).copied().unwrap_or(0) + 1);
        only_calls.then_some(objects)
    }

    /// `None` when an answer of the call is not read, or one version raises and
    /// the other does not.
    fn call(&mut self, call: &ast::ExprCall, within: &Body<'_>, row: &Names) -> Option<Ran> {
        let object = if self.owner.class_path.is_empty() {
            None
        } else {
            let Expr::Attribute(method) = call.func.as_ref() else {
                return None;
            };
            let built = match method.value.as_ref() {
                Expr::Call(built) => built,
                Expr::Name(object) if !row.contains_key(object.id.as_str()) => {
                    within.objects.get(object.id.as_str())?
                }
                _ => return None,
            };
            Some(built)
        };
        // A method's class, or the function.
        let subject = within.spelled.subject(self.called);
        if !subject.is_called(object.unwrap_or(call), row) {
            return None;
        }
        let object = match object {
            Some(object) => Some(self.arguments(object, row)?),
            None => None,
        };
        let subject = |module| Subject {
            module,
            owner: self.owner,
            object: object.as_ref(),
        };
        let (old, new) = (subject(self.old), subject(self.new));
        let (positional, mut keywords) = self.arguments(call, row)?;
        // A forwarder may name the parameters it hands on otherwise.
        for (name, _) in &mut keywords {
            let at = |parameter: &super::super::PythonParameter| parameter.name == *name;
            if let Some(at) = self.called.parameters.iter().position(at) {
                name.clone_from(&self.owner.parameters.get(at)?.name);
            }
        }
        // One adds literals of its own (`return fee(size, 3)`, #22645).
        if !std::ptr::eq(self.called, self.owner) {
            for (at, text) in fixed_arguments(self.called, self.owner).unwrap_or_default() {
                let Ok(Mod::Expression(literal)) = parse(text, Mode::Expression, "<literal>")
                else {
                    return None;
                };
                let value = self.value(&literal.body, &Names::new())?;
                keywords.push((self.owner.parameters.get(at)?.name.clone(), value));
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
            let (Answer::Returned(old), Answer::Returned(new)) = (old, new) else {
                return None;
            };
            let mut held = positional
                .iter()
                .chain(keywords.iter().map(|(_, value)| value));
            // The function may change what it is given.
            if object.is_some() || held.any(Value::holds_container) {
                return None;
            }
            old.equals(&new)?;
            let given = Given {
                object,
                call: (positional, keywords),
            };
            return Some(Ran {
                old,
                new,
                given: Some(given),
            });
        }
        let line = within.text.get(..at)?.matches('\n').count() + within.test.line;
        let written = within.text.get(at..usize::from(call.range().end()))?;
        let text = written.split_whitespace().collect::<Vec<_>>().join(" ");
        let given = Given {
            object,
            call: (positional, keywords),
        };
        let shown = given.text(self.owner).unwrap_or_else(|| text.clone());
        self.given.push(given);
        self.raises |= matches!(new, Answer::Raised(_));
        self.seen.push(ValueFact {
            file: Some(within.test.file.clone()),
            line,
            text,
            value: match (&new, new.repr()) {
                (Answer::Returned(_), Some(value)) => format!("{shown} == {value}"),
                (Answer::Raised(_), Some(raised)) => format!("{shown} raises {raised}"),
                (_, None) => shown,
            },
            context: ValueContext::FunctionArgument,
        });
        let value = |answer| match answer {
            Answer::Returned(value) => value,
            // Nothing reads the value of a call that raises.
            Answer::Raised(_) => Value::None,
        };
        Some(Ran {
            old: value(old),
            new: value(new),
            given: None,
        })
    }
}

/// The values a call returns in the old and in the new version.
struct Ran {
    old: Value,
    new: Value,
    /// The arguments, when the two values are not one.
    given: Option<Given>,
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
pub(super) mod tests;
