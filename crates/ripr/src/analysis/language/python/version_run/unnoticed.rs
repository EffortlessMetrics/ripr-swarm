//! Withholds credit where every test passes on both versions of a function
//! although one calls it with an input that tells them apart (#22250).
//!
//! ```python
//! def fee(size):
//!     if size >= 5:          # was: size > 5
//!         return "many"
//!     return "few"
//!
//! def test_five():
//!     assert isinstance(fee(5), str) is True
//! ```
//!
//! The assertion is exact and calls the function at the new limit, and it holds
//! whatever the function returns there. No list of such shapes would be
//! complete, so this reading runs the tests themselves: every statement of
//! every test that calls the function, once with the old file and once with the
//! new one. Where each check holds both times, no test can notice the edit.
//!
//! It speaks only when it has run all of them. A statement it cannot run, a
//! check that fails, or another way to reach the function leaves the credit as
//! it is.

use super::super::PythonOwner;
use super::super::constant_arithmetic::{RunOwnersAndTests, owner_calls_all_read};
use super::super::module_constants::body_bound_names;
use super::super::module_parse::parse_module_shared;
use super::super::owner_result_field::dedent;
use super::super::related_tests::PythonRelatedCandidate;
use super::super::term_activation::PythonTermEvidence;
use super::super::{PythonTest, admission::mentions_word};
use super::equal_answers::asserts;
use super::raised::only_item;
use super::telling_input::{Arguments, telling_input};
use super::witness::{Subject, may_replace, rows, spellings, with_sources};
use super::{BTreeSet, Locals, Module, Names, Run, Value, bind, builtins};
use crate::domain::ValueContext;
use crate::value_origins::LocatedValueFact as ValueFact;
use rustpython_parser::ast::{self, Expr, Mod, Stmt};

/// The longest edit read. Every changed line asks anew.
const MAX_EDIT: usize = 40;
/// Runs of one version over all tests and their table rows.
const MAX_RUNS: usize = 256;
/// Calls of the function in one run of a test.
const MAX_CALLS: usize = 64;
/// Steps of all tests together, shared by the lines of an edit: each of them
/// runs the tests again.
const MAX_STEPS: usize = 2_000_000;
/// The longest value a message shows.
const SHOWN: usize = 60;

/// The function as a test calls it, and what each call gave.
pub(super) struct Calls<'m, 'a> {
    subject: Subject<'m, 'a>,
    answers: Vec<(Arguments, Value)>,
    /// Steps the calls took.
    steps: usize,
}

/// What the tests of one edit may still cost.
struct Budget {
    runs: usize,
    steps: usize,
}

/// The evidence that every test passes with the old file and with the new one,
/// and what a check would have to ask. `line` is a line of the new file.
pub(in super::super) fn unnoticed_edit(
    owner: &PythonOwner,
    (old_source, source): (&str, &str),
    line: usize,
    candidates: &[PythonRelatedCandidate<'_>],
    run: RunOwnersAndTests<'_>,
) -> Option<PythonTermEvidence> {
    let (owners, all_tests) = run;
    let (old_lines, new_lines) = one_edit(owner, old_source, source)?;
    let tests: Vec<&PythonTest> = all_tests
        .iter()
        .filter(|test| {
            candidates
                .iter()
                .any(|candidate| candidate.test.file == test.file)
                && calls(test, owner)
        })
        .collect();
    let (seen, asked) = with_sources(owner, (old_source, source), line, |old, new| {
        let mut read = BTreeSet::new();
        let mut answers = Vec::new();
        let mut budget = Budget {
            runs: MAX_RUNS,
            steps: MAX_STEPS / new_lines.len().max(1),
        };
        for test in &tests {
            let ran = passes_on_both(owner, test, (old, new), &mut budget, &mut read)?;
            answers.extend(ran.into_iter().map(|answer| (*test, answer)));
        }
        // Another test, or another module (`demo.LIMIT = 3`), may give a name
        // the runs read another value.
        let module = owners
            .iter()
            .find(|module| module.is_module_owner() && module.file == owner.file)?;
        if answers.is_empty()
            || read.iter().any(|name| {
                module.foreign_writes.may_rebind(name, &owner.file)
                    || tests.iter().any(|test| may_replace(test, name))
            })
        {
            return None;
        }
        let seen = answers
            .iter()
            .map(|(test, (given, value))| observed(owner, test, given, value))
            .collect::<Vec<_>>();
        let unchecked = answers
            .iter()
            .find_map(|(_, (given, after))| unchecked(owner, old, given, after));
        let asked = unchecked.or_else(|| {
            let given: Vec<Arguments> = answers
                .iter()
                .map(|(_, (given, _))| given.clone())
                .collect();
            let lines: Vec<&str> = old_lines.iter().chain(&new_lines).copied().collect();
            let telling = telling_input(owner, (old, new), &given, &lines)?;
            Some(Asked {
                discriminator: telling.input,
                results: telling.results,
                unchecked: false,
            })
        })?;
        Some((seen, asked))
    })?;
    if !no_other_way(owner, source, candidates, run) {
        return None;
    }
    let mut observed_values = seen;
    crate::analysis::classify::sort_value_facts(&mut observed_values);
    observed_values.dedup();
    Some(PythonTermEvidence {
        unchecked: asked.unchecked,
        discriminator: asked.discriminator,
        observed_values,
        reason: format!(
            "every related test passes with the old code and with the new code; {}",
            asked.results
        ),
        infection: "Related tests reach the changed line, but every check they make holds with the old code and with the new code.".to_string(),
    })
}

/// Whether the tests that were run are all that can reach the function. What
/// they call is known, so the search for another way reads them as empty.
fn no_other_way(
    owner: &PythonOwner,
    source: &str,
    candidates: &[PythonRelatedCandidate<'_>],
    (owners, all_tests): RunOwnersAndTests<'_>,
) -> bool {
    // Every test of a candidate's file that calls the function was run.
    let related = |test: &PythonTest| {
        candidates
            .iter()
            .any(|candidate| candidate.test.file == test.file)
    };
    let emptied = |test: &PythonTest| {
        let mut test = test.clone();
        if calls(&test, owner) && related(&test) {
            test.body_text = format!("def {}():\n    pass\n", test.name);
            test.assertions.clear();
            test.value_helpers.clear();
        }
        test
    };
    let others: Vec<PythonTest> = all_tests.iter().map(emptied).collect();
    // A candidate may be a changed copy of its test.
    let tests: Vec<PythonTest> = candidates
        .iter()
        .map(|candidate| emptied(candidate.test))
        .collect();
    let related: Vec<PythonRelatedCandidate<'_>> = candidates
        .iter()
        .zip(&tests)
        .map(|(candidate, test)| PythonRelatedCandidate { test, ..*candidate })
        .collect();
    owner_calls_all_read(owner, Some(source), &related, (owners, &others))
}

/// The lines before and after, where the two files differ in one place and that
/// place lies in the function. With a second edit, what the first one does
/// alone is not known.
fn one_edit<'s>(
    owner: &PythonOwner,
    old_source: &'s str,
    source: &'s str,
) -> Option<(Vec<&'s str>, Vec<&'s str>)> {
    let old: Vec<&str> = old_source.lines().collect();
    let new: Vec<&str> = source.lines().collect();
    let above = old
        .iter()
        .zip(&new)
        .take_while(|(old, new)| old == new)
        .count();
    let below = old
        .iter()
        .skip(above)
        .rev()
        .zip(new.iter().skip(above).rev())
        .take_while(|(old, new)| old == new)
        .count();
    let (old, new) = (
        old.get(above..old.len().checked_sub(below)?)?,
        new.get(above..new.len().checked_sub(below)?)?,
    );
    if old.len().max(new.len()) > MAX_EDIT {
        return None;
    }
    // Two edits with an unchanged line between them, even a blank one, look
    // like one long one.
    let kept = new.iter().any(|line| old.contains(line));
    (!kept && above + 1 >= owner.start_line && above + new.len() <= owner.end_line)
        .then(|| (old.to_vec(), new.to_vec()))
}

/// Whether the test names the function, by its own name or by an alias.
fn calls(test: &PythonTest, owner: &PythonOwner) -> bool {
    mentions_word(&test.body_text, &owner.name)
        || test.imports.iter().any(|import| {
            import.imported == owner.name && mentions_word(&test.body_text, &import.alias)
        })
}

/// The function's calls with what the new version returned, when the test
/// passes with both versions for each of its rows.
fn passes_on_both(
    owner: &PythonOwner,
    test: &PythonTest,
    (old, new): (&Module<'_>, &Module<'_>),
    budget: &mut Budget,
    read: &mut BTreeSet<String>,
) -> Option<Vec<(Arguments, Value)>> {
    // A row marked `xfail` is no part of the table, and may still run.
    if test
        .parametrize
        .as_ref()
        .is_some_and(|cases| cases.dropped_expected_failures || cases.may_have_more)
    {
        return None;
    }
    let text = dedent(&test.body_text);
    let spelled = spellings(owner, test)?;
    let parsed = parse_module_shared(&test.file, &text).ok()?;
    let Mod::Module(body) = parsed.as_ref() else {
        return None;
    };
    let [Stmt::FunctionDef(function)] = body.body.as_slice() else {
        return None;
    };
    // The file's own small functions, `def wrap(value): return "x"`.
    let helpers = test
        .value_helpers
        .iter()
        .map(|helper| helper.definition.as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    let parsed = parse_module_shared(&test.file, &helpers).ok()?;
    let Mod::Module(helper_body) = parsed.as_ref() else {
        return None;
    };
    let file = Module::read(&helpers, &helper_body.body);
    // A name the test binds, or is given by a fixture, is no built-in.
    let mut bound = body_bound_names(&function.body)?;
    let arguments = &function.args;
    bound.extend(
        arguments
            .posonlyargs
            .iter()
            .chain(&arguments.args)
            .chain(&arguments.kwonlyargs)
            .map(|argument| argument.def.arg.to_string()),
    );
    if arguments.vararg.is_some() || arguments.kwarg.is_some() {
        return None;
    }
    let locals = Locals { bound };
    let rows = rows(test, MAX_RUNS + 1);
    if rows.is_empty() {
        return None;
    }
    budget.runs = budget.runs.checked_sub(rows.len())?;
    let mut answers = Vec::new();
    for row in rows {
        let mut passes =
            |module| {
                let mut run = Run::new(&file);
                run.test = Some(Calls {
                    subject: spelled.subject(owner, module),
                    answers: Vec::new(),
                    steps: 0,
                });
                let mut names = row.clone();
                checks_hold(&mut run, test, &function.body, &mut names, &locals)?;
                // The file may bind `len` or `bool` itself. Its own helpers are the
                // functions that are run.
                let outside = test.constant_rebinding.outside_test_names.as_deref()?;
                if run.read.iter().any(|name| {
                    !file.functions.contains_key(name.as_str()) && outside.contains(name)
                }) {
                    return None;
                }
                read.extend(std::mem::take(&mut run.read));
                let ran = run.test?;
                budget.steps = budget.steps.checked_sub(run.steps + ran.steps)?;
                Some(ran.answers)
            };
        passes(old)?;
        answers.extend(passes(new)?);
    }
    Some(answers)
}

/// Runs the statements. `None` where one cannot be run or a check fails.
fn checks_hold(
    run: &mut Run<'_, '_>,
    test: &PythonTest,
    body: &[Stmt],
    names: &mut Names,
    locals: &Locals,
) -> Option<()> {
    for statement in body {
        run.step()?;
        match statement {
            Stmt::Assert(assertion) => {
                run.local_value(&assertion.test, names, locals)?
                    .truth()
                    .then_some(())?;
            }
            Stmt::Expr(expression) => match expression.value.as_ref() {
                Expr::Constant(_) => {}
                Expr::Call(call) if asserts(call) => {
                    unittest_check(run, test, call, names, locals)?.then_some(())?;
                }
                value => {
                    run.local_value(value, names, locals)?;
                }
            },
            Stmt::If(branch) => {
                let taken = run.local_value(&branch.test, names, locals)?.truth();
                let body = if taken { &branch.body } else { &branch.orelse };
                checks_hold(run, test, body, names, locals)?;
            }
            Stmt::For(each) => {
                let (Value::List(items) | Value::Tuple(items)) =
                    run.local_value(&each.iter, names, locals)?
                else {
                    return None;
                };
                for item in items {
                    bind(&each.target, item, names)?;
                    checks_hold(run, test, &each.body, names, locals)?;
                }
                checks_hold(run, test, &each.orelse, names, locals)?;
            }
            Stmt::With(with) => {
                let (item, body) = only_item(with)?;
                let expected = run.expected_error(test, item, names)?;
                match item.optional_vars.as_deref() {
                    None => {}
                    // `as error` binds what this reading has no value for.
                    Some(Expr::Name(name)) => {
                        names.remove(name.id.as_str());
                    }
                    Some(_) => return None,
                }
                // Names the block bound before it raised are not followed.
                let mut inside = names.clone();
                if checks_hold(run, test, body, &mut inside, locals).is_some() {
                    return None;
                }
                expected.holds(&run.raised.take()?)?;
                let bound = body_bound_names(body)?;
                names.retain(|name, _| !bound.contains(name));
            }
            // Straight-line code reads the same in a test as in a function.
            Stmt::Assign(_) | Stmt::AnnAssign(_) | Stmt::AugAssign(_) | Stmt::Pass(_) => {
                run.block(std::slice::from_ref(statement), names, locals)?;
            }
            _ => return None,
        }
    }
    Some(())
}

/// Whether `self.assertEqual(a, b)` and its kind hold.
fn unittest_check(
    run: &mut Run<'_, '_>,
    test: &PythonTest,
    call: &ast::ExprCall,
    names: &Names,
    locals: &Locals,
) -> Option<bool> {
    let Expr::Attribute(method) = call.func.as_ref() else {
        return None;
    };
    let method = method.attr.as_str();
    // The class may bring an `assertEqual` of its own.
    if names.contains_key("self")
        || test
            .constant_rebinding
            .outside_test_names
            .as_deref()?
            .iter()
            .any(|name| name == method)
    {
        return None;
    }
    // The message is read before the check, so the call in it runs.
    for keyword in &call.keywords {
        if keyword.arg.as_ref()?.as_str() != "msg" {
            return None;
        }
        run.local_value(&keyword.value, names, locals)?;
    }
    let kinds = match (method, call.args.as_slice()) {
        ("assertIsInstance", [value, kind]) => {
            let value = run.local_value(value, names, locals)?;
            return run.is_kind(&value, kind, names, locals);
        }
        _ => call
            .args
            .iter()
            .map(|argument| run.local_value(argument, names, locals))
            .collect::<Option<Vec<_>>>()?,
    };
    let compare = |op: ast::CmpOp| match kinds.as_slice() {
        [left, right] | [left, right, _] => builtins::compare(&op, left, right),
        _ => None,
    };
    let one = || match kinds.as_slice() {
        [value] | [value, _] => Some(value),
        _ => None,
    };
    match method {
        "assertEqual" => compare(ast::CmpOp::Eq),
        "assertNotEqual" => compare(ast::CmpOp::NotEq),
        "assertIs" => compare(ast::CmpOp::Is),
        "assertIsNot" => compare(ast::CmpOp::IsNot),
        "assertIn" => compare(ast::CmpOp::In),
        "assertNotIn" => compare(ast::CmpOp::NotIn),
        "assertGreater" => compare(ast::CmpOp::Gt),
        "assertGreaterEqual" => compare(ast::CmpOp::GtE),
        "assertLess" => compare(ast::CmpOp::Lt),
        "assertLessEqual" => compare(ast::CmpOp::LtE),
        "assertTrue" => one().map(Value::truth),
        "assertFalse" => one().map(|value| !value.truth()),
        "assertIsNone" => one().map(|value| matches!(value, Value::None)),
        "assertIsNotNone" => one().map(|value| !matches!(value, Value::None)),
        _ => None,
    }
}

/// What a test would have to ask.
struct Asked {
    discriminator: String,
    results: String,
    unchecked: bool,
}

/// The check of a tested call that would tell the versions apart.
fn unchecked(
    owner: &PythonOwner,
    old: &Module<'_>,
    given: &Arguments,
    after: &Value,
) -> Option<Asked> {
    let before = Run::new(old).call(&owner.name, given.0.clone(), given.1.clone())?;
    // `2` made `2.0` would need another kind of check.
    if before.equals(after)? {
        return None;
    }
    let call = spelled_call(owner, given)?;
    let (before, after) = (before.repr()?, after.repr()?);
    [&call, &before, &after]
        .iter()
        .all(|text| text.len() <= SHOWN)
        .then(|| Asked {
            results: format!(
                "`{call}` returns `{before}` with the old code and `{after}` with the new code, and no check depends on it"
            ),
            discriminator: format!("{call} == {after}"),
            unchecked: true,
        })
}

fn spelled_call(owner: &PythonOwner, (positional, keywords): &Arguments) -> Option<String> {
    let given = positional
        .iter()
        .map(Value::repr)
        .chain(
            keywords
                .iter()
                .map(|(name, value)| Some(format!("{name}={}", value.repr()?))),
        )
        .collect::<Option<Vec<_>>>()?;
    Some(format!("{}({})", owner.name, given.join(", ")))
}

fn observed(owner: &PythonOwner, test: &PythonTest, given: &Arguments, value: &Value) -> ValueFact {
    let call = spelled_call(owner, given).unwrap_or_else(|| format!("{}(...)", owner.name));
    ValueFact {
        file: Some(test.file.clone()),
        line: test.line,
        value: match value.repr() {
            Some(value) => format!("{call} == {value}"),
            None => call.clone(),
        },
        text: call,
        context: ValueContext::FunctionArgument,
    }
}

impl Run<'_, '_> {
    /// A call only a test's own code is read for: the function under test, and
    /// built-ins that say little about what they are given. `Some(None)` for
    /// any other call.
    pub(super) fn test_call(
        &mut self,
        call: &ast::ExprCall,
        names: &Names,
    ) -> Option<Option<Value>> {
        let Some(test) = &self.test else {
            return Some(None);
        };
        let subject = test.subject;
        if subject.is_called(call, names) {
            if test.answers.len() >= MAX_CALLS {
                return None;
            }
            let given = self.arguments(call, names)?;
            let mut run = Run::new(subject.module);
            let value = run.call(subject.owner, given.0.clone(), given.1.clone());
            self.read.extend(run.read);
            self.raised = run.raised;
            self.test.as_mut()?.steps += run.steps;
            let value = value?;
            self.test.as_mut()?.answers.push((given, value.clone()));
            return Some(Some(value));
        }
        if let Expr::Attribute(method) = call.func.as_ref() {
            let (name, argument) = match (method.attr.as_str(), call.args.as_slice()) {
                (name @ ("isupper" | "islower"), []) => (name, None),
                (name @ ("count" | "find"), [argument]) => (name, Some(argument)),
                _ => return Some(None),
            };
            if !call.keywords.is_empty() {
                return None;
            }
            let receiver = self.value(&method.value, names)?;
            let argument = match argument {
                Some(argument) => Some(self.value(argument, names)?),
                None => None,
            };
            return text_method(&receiver, name, argument.as_ref()).map(Some);
        }
        let Expr::Name(name) = call.func.as_ref() else {
            return Some(None);
        };
        let name = name.id.as_str();
        if !self.is_builtin(name, names)
            || !matches!(
                name,
                "isinstance" | "print" | "repr" | "sorted" | "any" | "all" | "len"
            )
        {
            return Some(None);
        }
        let value = match (name, call.args.as_slice()) {
            ("isinstance", [value, kind]) if call.keywords.is_empty() => {
                let value = self.value(value, names)?;
                self.is_kind(&value, kind, names, &Locals { bound: Vec::new() })
                    .map(Value::Bool)?
            }
            // `end` and `sep` take text or `None` only.
            ("print", _) if call.keywords.is_empty() => {
                self.arguments(call, names)?;
                Value::None
            }
            (_, [of]) if call.keywords.is_empty() => {
                let items = match (name, self.distinct(of, names)?) {
                    ("repr", None) => Value::Str(self.value(of, names)?.repr()?),
                    ("repr", Some(_)) => return None,
                    (_, Some(items)) => Value::Tuple(items),
                    (_, None) => self.value(of, names)?,
                };
                match (name, items) {
                    ("repr", text) => text,
                    ("len", items) => builtins::function("len", &[items])?,
                    ("sorted", Value::List(items) | Value::Tuple(items)) => {
                        Value::List(in_order(items)?)
                    }
                    ("any", Value::List(items) | Value::Tuple(items)) => {
                        Value::Bool(items.iter().any(Value::truth))
                    }
                    ("all", Value::List(items) | Value::Tuple(items)) => {
                        Value::Bool(items.iter().all(Value::truth))
                    }
                    _ => return None,
                }
            }
            _ => return None,
        };
        self.read.insert(name.to_string());
        Some(Some(value))
    }

    /// `type(value) is str` and `type(value) == str`. `Some(None)` for any
    /// other comparison.
    pub(super) fn compared_type(
        &mut self,
        compare: &ast::ExprCompare,
        names: &Names,
    ) -> Option<Option<bool>> {
        if self.test.is_none() {
            return Some(None);
        }
        let (Expr::Call(call), [op], [Expr::Name(kind)]) = (
            compare.left.as_ref(),
            compare.ops.as_slice(),
            compare.comparators.as_slice(),
        ) else {
            return Some(None);
        };
        let ([value], true) = (call.args.as_slice(), call.keywords.is_empty()) else {
            return Some(None);
        };
        if !matches!(call.func.as_ref(), Expr::Name(name)
            if name.id.as_str() == "type" && self.is_builtin("type", names))
        {
            return Some(None);
        }
        let same = match op {
            ast::CmpOp::Is | ast::CmpOp::Eq => true,
            ast::CmpOp::IsNot | ast::CmpOp::NotEq => false,
            _ => return None,
        };
        let value = self.value(value, names)?;
        let kind = kind.id.as_str();
        if !self.is_builtin(kind, names) || !KINDS.contains(&kind) {
            return None;
        }
        self.read.extend(["type".to_string(), kind.to_string()]);
        Some(Some((kind_of(&value) == kind) == same))
    }

    /// `isinstance(value, kind)` for the built-in kinds.
    fn is_kind(
        &mut self,
        value: &Value,
        kind: &Expr,
        names: &Names,
        locals: &Locals,
    ) -> Option<bool> {
        let kinds = match kind {
            Expr::Tuple(kinds) => kinds.elts.as_slice(),
            kind => std::slice::from_ref(kind),
        };
        let mut held = false;
        for kind in kinds {
            let Expr::Name(name) = kind else {
                return None;
            };
            let name = name.id.as_str();
            if !self.is_builtin(name, names)
                || locals.unbound(kind, names)
                || !KINDS.contains(&name)
            {
                return None;
            }
            self.read.insert(name.to_string());
            held |= kind_of(value) == name
                || name == "object"
                || (name == "int" && matches!(value, Value::Bool(_)));
        }
        Some(held)
    }

    pub(super) fn is_builtin(&self, name: &str, names: &Names) -> bool {
        !names.contains_key(name)
            && !self.module.functions.contains_key(name)
            && self.module.names.unbound(name)
    }

    /// The items of `set(items)` or `{a, b}`, which are read only where their
    /// order does not matter. `Some(None)` for any other expression.
    fn distinct(&mut self, expression: &Expr, names: &Names) -> Option<Option<Vec<Value>>> {
        let items = match expression {
            Expr::Set(set) => self.values(&set.elts, names)?,
            Expr::Call(call)
                if matches!(call.func.as_ref(), Expr::Name(name)
                    if name.id.as_str() == "set" && self.is_builtin("set", names)) =>
            {
                self.read.insert("set".to_string());
                match (call.args.as_slice(), call.keywords.as_slice()) {
                    ([], []) => Vec::new(),
                    ([of], []) => match self.value(of, names)? {
                        Value::List(items) | Value::Tuple(items) => items,
                        _ => return None,
                    },
                    _ => return None,
                }
            }
            _ => return Some(None),
        };
        let mut distinct: Vec<Value> = Vec::new();
        for item in items {
            // Python hashes each, and raises for a list.
            if item.holds_container() {
                return None;
            }
            let mut known = false;
            for held in &distinct {
                known |= held.equals(&item)?;
            }
            if !known {
                distinct.push(item);
            }
        }
        Some(Some(distinct))
    }

    fn arguments(&mut self, call: &ast::ExprCall, names: &Names) -> Option<Arguments> {
        let mut positional = Vec::new();
        for argument in &call.args {
            let Expr::Starred(spread) = argument else {
                positional.push(self.value(argument, names)?);
                continue;
            };
            let (Value::List(items) | Value::Tuple(items)) = self.value(&spread.value, names)?
            else {
                return None;
            };
            positional.extend(items);
        }
        let mut keywords = Vec::new();
        for keyword in &call.keywords {
            let value = self.value(&keyword.value, names)?;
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
}

/// The kinds [`kind_of`] answers for, and the one of every value.
const KINDS: [&str; 8] = [
    "str", "int", "float", "bool", "list", "tuple", "dict", "object",
];

fn kind_of(value: &Value) -> &'static str {
    match value {
        Value::None => "NoneType",
        Value::Bool(_) => "bool",
        Value::Int(_) => "int",
        Value::Float(_) => "float",
        Value::Str(_) => "str",
        Value::List(_) => "list",
        Value::Tuple(_) => "tuple",
        Value::Dict(_) => "dict",
    }
}

fn text_method(receiver: &Value, name: &str, argument: Option<&Value>) -> Option<Value> {
    let count = |count: usize| i128::try_from(count).ok().map(Value::Int);
    match (receiver, name, argument) {
        (Value::Str(text), "isupper", None) => Some(Value::Bool(
            text.bytes().any(|letter| letter.is_ascii_uppercase())
                && !text.bytes().any(|letter| letter.is_ascii_lowercase()),
        )),
        (Value::Str(text), "islower", None) => Some(Value::Bool(
            text.bytes().any(|letter| letter.is_ascii_lowercase())
                && !text.bytes().any(|letter| letter.is_ascii_uppercase()),
        )),
        (Value::Str(text), "count", Some(Value::Str(part))) if !part.is_empty() => {
            count(text.matches(part.as_str()).count())
        }
        (Value::Str(text), "find", Some(Value::Str(part))) => match text.find(part.as_str()) {
            Some(at) => count(at),
            None => Some(Value::Int(-1)),
        },
        (Value::List(items) | Value::Tuple(items), "count", Some(value)) => {
            let mut held = 0;
            for item in items {
                held += usize::from(item.equals(value)?);
            }
            count(held)
        }
        _ => None,
    }
}

/// `sorted(items)` for numbers alone or texts alone.
fn in_order(items: Vec<Value>) -> Option<Vec<Value>> {
    let mut sorted: Vec<Value> = Vec::new();
    for item in items {
        let mut at = sorted.len();
        while let Some(before) = at.checked_sub(1) {
            if !builtins::compare(&ast::CmpOp::Lt, &item, sorted.get(before)?)? {
                break;
            }
            at = before;
        }
        sorted.insert(at, item);
    }
    Some(sorted)
}

#[cfg(test)]
mod tests;
