//! A changed `if` / `elif` that compares a sequence parameter's length with an
//! integer (#20255).
//!
//! `elif len(item_list) > 5:` compares a computed operand, so the boundary
//! reader could not place a call's literal list on it: a test passing five and
//! six items stayed unread, and a test passing two items kept the oracle's
//! `exposed`. This reads the item count of the list, tuple or plain string
//! each strong call passes and evaluates the comparison on it.
//!
//! The reading is syntax-backed and closed:
//! - the condition is exactly one `<`, `<=`, `>` or `>=` between `len(name)`
//!   and an integer literal, and on a changed line the old condition is the
//!   same shape over the same name;
//! - `name` is a parameter the owner never rebinds, or a local bound once, as
//!   an earlier statement of the owner body, to a same-length copy of one
//!   (`[f(x) for x in items]`, `list(items)`, `tuple(items)`,
//!   `sorted(items)`);
//! - every earlier mention of either name reads it in a way that cannot
//!   change its length;
//! - no loop, `try`, `with` or nested scope encloses the condition, and the
//!   builtins the shape names are not rebound.
//!
//! On a changed line a call is a witness when the old and the new comparison
//! give its length different results. An added condition has no old result:
//! the tests must then pass both the length at the bound and one for which
//! the condition holds, because the bound alone may leave the new arm unrun.
//! When the diff inserts the whole arm and the comparison is strict, the length
//! at the bound runs the old code, so only one that enters is needed (#21929).
//!
//! Static evidence only: this counts literals, it does not run the test.

use super::guarded_rebinding::owner_function;
use super::inserted_guard::EnteringLength;
use super::{
    BoundaryActivation, CallRow, ObservedCalls, PythonBoundaryEvidence, discarded_call,
    predicate_condition, setup_side, strong_owner_call_rows_detail, test_body_after_header,
    unrebound_constants,
};
use crate::analysis::language::python::approx_band::parse_expression;
use crate::analysis::language::python::assertion_selection::PythonAssertionFocus;
use crate::analysis::language::python::discriminators::python_string_literal_value;
use crate::analysis::language::python::module_constants::{
    ModuleBindingFacts, body_bound_names, visit_exprs_in_statements, visit_statements,
};
use crate::analysis::language::python::related_tests::{
    PythonRelatedCandidate, is_python_identifier_char,
};
use crate::analysis::language::python::source_facts::parse_module_result;
use crate::analysis::language::python::source_utils::SourceText;
use crate::analysis::language::python::{OwnerKind, PythonOwner};
use crate::domain::ValueContext;
use crate::value_origins::LocatedValueFact as ValueFact;
use rustpython_parser::ast::{self, CmpOp, Constant, Expr, ExprContext, Mod, Ranged, Stmt};
use rustpython_parser::{Mode, parse};
use std::collections::BTreeMap;

/// The item count of a list or tuple display (`["a", b, f()]`). None for a
/// display with a starred item and for any other expression.
pub(super) fn display_length(text: &str) -> Option<usize> {
    if !text.trim_start().starts_with(['[', '(']) {
        return None;
    }
    let items = match parse_expression(text)? {
        Expr::List(list) => list.elts,
        Expr::Tuple(tuple) => tuple.elts,
        _ => return None,
    };
    (!items.iter().any(|item| matches!(item, Expr::Starred(_)))).then_some(items.len())
}

/// A collection length static evidence can read without running the test:
/// a list/tuple/set display, a dict-literal `.keys()` / `.values()` / `.items()`,
/// or an unfiltered generator over one of those iterables (`#22302`).
pub(super) fn static_length(text: &str) -> Option<usize> {
    display_length(text)
        .or_else(|| set_display_length(text))
        .or_else(|| range_literal_length(text))
        .or_else(|| dict_view_length(text))
        .or_else(|| generator_length(text))
}

fn strip_outer_parens(text: &str) -> &str {
    let mut trimmed = text.trim();
    loop {
        let inner = trimmed
            .strip_prefix('(')
            .and_then(|rest| rest.strip_suffix(')'))
            .map(str::trim);
        let Some(inner) = inner else {
            break;
        };
        if parse_expression(inner).is_none() {
            break;
        }
        trimmed = inner;
    }
    trimmed
}

fn set_display_length(text: &str) -> Option<usize> {
    let text = strip_outer_parens(text);
    if !text.starts_with('{') {
        return None;
    }
    let Mod::Expression(expression) = parse(text, Mode::Expression, "<argument>").ok()? else {
        return None;
    };
    let Expr::Set(set) = expression.body.as_ref() else {
        return None;
    };
    distinct_literal_elements(text, &set.elts)
}

fn dict_view_length(text: &str) -> Option<usize> {
    let text = strip_outer_parens(text);
    for suffix in [".keys()", ".values()", ".items()"] {
        let Some(dict) = text.strip_suffix(suffix) else {
            continue;
        };
        let keys = super::super::call_variant::literal_dict_keys(dict.trim())?;
        let unique: std::collections::BTreeSet<String> = keys.into_iter().collect();
        return Some(unique.len());
    }
    None
}

fn generator_length(text: &str) -> Option<usize> {
    let text = text.trim();
    let Mod::Expression(expression) = parse(text, Mode::Expression, "<argument>").ok()? else {
        return None;
    };
    let Expr::GeneratorExp(generator) = expression.body.as_ref() else {
        return None;
    };
    if generator.generators.len() != 1 {
        return None;
    }
    let comprehension = &generator.generators[0];
    if comprehension.is_async || !comprehension.ifs.is_empty() {
        return None;
    }
    if matches!(
        &*generator.elt,
        Expr::GeneratorExp(_) | Expr::ListComp(_) | Expr::SetComp(_) | Expr::DictComp(_)
    ) {
        return None;
    }
    if matches!(
        &comprehension.iter,
        Expr::GeneratorExp(_) | Expr::ListComp(_) | Expr::SetComp(_) | Expr::DictComp(_)
    ) {
        return None;
    }
    static_length(expr_source(text, &comprehension.iter)?)
}

/// Distinct scalar literals in a set display; None when any element is unread.
fn distinct_literal_elements(source: &str, elements: &[Expr]) -> Option<usize> {
    let mut distinct: Vec<String> = Vec::new();
    for element in elements {
        if matches!(element, Expr::Starred(_)) {
            return None;
        }
        let value = super::literal_value(expr_source(source, element)?)?;
        if distinct
            .iter()
            .any(|existing| super::literals_equal(existing, &value) == Some(true))
        {
            continue;
        }
        distinct.push(value);
    }
    Some(distinct.len())
}

fn expr_source<'a>(source: &'a str, expr: &Expr) -> Option<&'a str> {
    source.get(usize::from(expr.start())..usize::from(expr.end()))
}

fn range_literal_length(text: &str) -> Option<usize> {
    let text = strip_outer_parens(text);
    let Expr::Call(call) = parse_expression(text)? else {
        return None;
    };
    let Expr::Name(func) = call.func.as_ref() else {
        return None;
    };
    if func.id.as_str() != "range" || !call.keywords.is_empty() {
        return None;
    }
    match call.args.as_slice() {
        [end] => integer(end),
        [start, end] => {
            let start = integer(start)?;
            let end = integer(end)?;
            end.checked_sub(start)
        }
        _ => None,
    }
}

/// Whether the test body, below its header, names `name` exactly once. The
/// keyword of a `name=name` argument is not a mention.
pub(super) fn named_once(test_text: &str, name: &str) -> bool {
    test_body_after_header(test_text).is_some_and(|body| {
        body.match_indices(name)
            .filter(|(start, _)| {
                let after = &body[start + name.len()..];
                !body[..*start].ends_with(is_python_identifier_char)
                    && !after.starts_with(is_python_identifier_char)
                    && (!after.starts_with('=') || after.starts_with("=="))
            })
            .count()
            == 1
    })
}

/// `len(name) <op> bound`, read with the length on the left.
#[derive(Clone, Debug, PartialEq, Eq)]
struct LengthTest {
    name: String,
    op: CmpOp,
    bound: usize,
}

impl LengthTest {
    fn read(condition: &Expr) -> Option<Self> {
        let Expr::Compare(compare) = condition else {
            return None;
        };
        let ([op], [right]) = (compare.ops.as_slice(), compare.comparators.as_slice()) else {
            return None;
        };
        if let (Some(name), Some(bound)) = (measured_name(&compare.left), integer(right)) {
            return Some(Self {
                name: name.to_string(),
                op: *op,
                bound,
            });
        }
        let (bound, name) = (integer(&compare.left)?, measured_name(right)?);
        let op = match op {
            CmpOp::Lt => CmpOp::Gt,
            CmpOp::LtE => CmpOp::GtE,
            CmpOp::Gt => CmpOp::Lt,
            CmpOp::GtE => CmpOp::LtE,
            other => *other,
        };
        Some(Self {
            name: name.to_string(),
            op,
            bound,
        })
    }

    fn is_relational(&self) -> bool {
        matches!(self.op, CmpOp::Lt | CmpOp::LtE | CmpOp::Gt | CmpOp::GtE)
    }

    fn holds(&self, length: usize) -> Option<bool> {
        Some(match self.op {
            CmpOp::Eq => length == self.bound,
            CmpOp::NotEq => length != self.bound,
            CmpOp::Lt => length < self.bound,
            CmpOp::LtE => length <= self.bound,
            CmpOp::Gt => length > self.bound,
            CmpOp::GtE => length >= self.bound,
            _ => return None,
        })
    }
}

/// `name` in `len(name)`.
fn measured_name(expr: &Expr) -> Option<&str> {
    let Expr::Call(call) = expr else {
        return None;
    };
    match (call.func.as_ref(), call.args.as_slice()) {
        (Expr::Name(function), [Expr::Name(name)])
            if function.id.as_str() == "len" && call.keywords.is_empty() =>
        {
            Some(name.id.as_str())
        }
        _ => None,
    }
}

fn integer(expr: &Expr) -> Option<usize> {
    match expr {
        Expr::Constant(constant) => match &constant.value {
            Constant::Int(value) => value.to_string().parse().ok(),
            _ => None,
        },
        _ => None,
    }
}

/// An earlier condition over the same length that decides whether the changed
/// one is reached.
#[derive(Clone, Debug)]
enum Earlier {
    Compared(LengthTest),
    NonEmpty,
    Empty,
}

impl Earlier {
    fn read(condition: &Expr, names: &[&str]) -> Option<Self> {
        let known =
            |expr: &Expr| matches!(expr, Expr::Name(name) if names.contains(&name.id.as_str()));
        match condition {
            expr if known(expr) => Some(Self::NonEmpty),
            Expr::UnaryOp(unary)
                if matches!(unary.op, ast::UnaryOp::Not) && known(&unary.operand) =>
            {
                Some(Self::Empty)
            }
            _ => LengthTest::read(condition)
                .filter(|test| names.contains(&test.name.as_str()))
                .map(Self::Compared),
        }
    }

    fn takes(&self, length: usize) -> bool {
        match self {
            Self::Compared(test) => test.holds(length) == Some(true),
            Self::NonEmpty => length > 0,
            Self::Empty => length == 0,
        }
    }
}

/// The changed condition, its place in the owner and the parameter whose
/// length it reads.
struct LengthGuard {
    new: LengthTest,
    old: Option<LengthTest>,
    parameter: String,
    /// Each condition on the way to the changed one, and the result it must
    /// have for a call to get there.
    earlier: Vec<(Earlier, bool)>,
    /// A step above the condition may raise (`int(x)`, `n += 1`), so a test
    /// that expects an exception may never get to the condition.
    may_raise_first: bool,
    /// The diff inserts the whole arm and its comparison is strict, so the
    /// length at the bound runs the old code (`inserted_guard.rs`, #21929).
    entering_is_enough: bool,
}

/// The condition text of a line that is exactly one `if` / `elif` header.
fn header_condition(line: &str) -> Option<Expr> {
    let line = super::super::truthiness_swap::strip_trailing_comment(line).trim();
    let condition = line
        .strip_prefix("if ")
        .or_else(|| line.strip_prefix("elif "))?;
    parse_expression(condition.trim_end().strip_suffix(':')?)
}

impl LengthGuard {
    fn read(
        line_text: &str,
        old_line_text: Option<&str>,
        owner: &PythonOwner,
        source: &str,
    ) -> Option<Self> {
        let new =
            LengthTest::read(&header_condition(line_text)?).filter(LengthTest::is_relational)?;
        let old = match old_line_text.filter(|old| !old.trim().is_empty()) {
            Some(old) => Some(
                LengthTest::read(&header_condition(old)?)
                    .filter(|old| old.is_relational() && old.name == new.name)?,
            ),
            None => None,
        };
        if !matches!(
            owner.owner_kind,
            Some(OwnerKind::Function | OwnerKind::Method | OwnerKind::ClassMethod)
        ) || owner
            .decorators
            .iter()
            .any(|name| !matches!(name.as_str(), "staticmethod" | "classmethod"))
            || owner.term_facts.may_yield()
        {
            return None;
        }
        let Mod::Module(module) = parse_module_result(&owner.file, source).ok()? else {
            return None;
        };
        let function = owner_function(&module.body, source, owner)?;
        let text = SourceText::new(source);
        let changed = line_text.trim();
        let mut lines = source
            .lines()
            .enumerate()
            .skip(owner.start_line)
            .take(owner.end_line.saturating_sub(owner.start_line))
            .filter(|(_, line)| line.trim() == changed)
            .map(|(index, _)| index + 1);
        let (Some(line), None) = (lines.next(), lines.next()) else {
            return None;
        };
        let mut path = Vec::new();
        let condition = condition_on_line(&function.body, line, &text, &mut path)?;

        let parameters: Vec<&str> = function
            .args
            .posonlyargs
            .iter()
            .chain(&function.args.args)
            .chain(&function.args.kwonlyargs)
            .map(|parameter| parameter.def.arg.as_str())
            .collect();
        let parameter = if parameters.contains(&new.name.as_str()) {
            new.name.as_str()
        } else {
            let build = built_from(&function.body, &new.name)?;
            if !parameters.contains(&build.parameter)
                || build.end > usize::from(condition.range().start())
            {
                return None;
            }
            build.parameter
        };
        let bound = body_bound_names(&function.body)?;
        let module_bindings = ModuleBindingFacts::of(source, &module.body);
        let builtin_ok = |name: &str| {
            module_bindings.unbound(name)
                && !bound.iter().any(|local| local == name)
                && !owner
                    .parameters
                    .iter()
                    .any(|parameter| parameter.name == name)
        };
        if !["len", "list", "tuple", "sorted"]
            .into_iter()
            .all(builtin_ok)
        {
            return None;
        }
        let mut names = vec![new.name.as_str()];
        if parameter != new.name {
            names.push(parameter);
        }
        if !only_measured_before(
            function,
            source,
            &names,
            usize::from(condition.range().end()),
        ) {
            return None;
        }
        let earlier = path
            .into_iter()
            .map(|(test, needed)| Some((Earlier::read(test, &names)?, needed)))
            .collect::<Option<_>>()?;
        let may_raise_first = !only_plain_steps_before(
            &function.body,
            &names,
            usize::from(condition.range().start()),
        ) || !builtin_ok("str");
        Some(Self {
            parameter: parameter.to_string(),
            new,
            old,
            earlier,
            may_raise_first,
            entering_is_enough: false,
        })
    }

    fn reached(&self, length: usize) -> bool {
        self.earlier
            .iter()
            .all(|(earlier, needed)| earlier.takes(length) == *needed)
    }

    /// Whether the old and the new comparison give `length` different results.
    fn splits(&self, old: &LengthTest, length: usize) -> bool {
        self.reached(length) && old.holds(length) != self.new.holds(length)
    }

    /// The lengths beside every bound the conditions name, nearest the new
    /// bound first: the results can change only there, so an input any length
    /// gives is given by one of these.
    fn candidates(&self) -> Vec<usize> {
        let mut lengths = vec![0, 1];
        let bounds =
            [&self.new]
                .into_iter()
                .chain(&self.old)
                .chain(
                    self.earlier
                        .iter()
                        .filter_map(|(earlier, _)| match earlier {
                            Earlier::Compared(test) => Some(test),
                            Earlier::NonEmpty | Earlier::Empty => None,
                        }),
                );
        for test in bounds {
            lengths.extend(test.bound.checked_sub(1));
            lengths.push(test.bound);
            lengths.extend(test.bound.checked_add(1));
        }
        lengths.sort_unstable_by_key(|length| (length.abs_diff(self.new.bound), *length));
        lengths.dedup();
        lengths
    }

    /// What the calls passing the `seen` lengths establish.
    fn read_calls(&self, seen: &[usize]) -> Reading {
        let candidates = self.candidates();
        let entered =
            |length: &usize| self.reached(*length) && self.new.holds(*length) == Some(true);
        match &self.old {
            Some(old) => {
                if seen.iter().any(|length| self.splits(old, *length)) {
                    return Reading::Witnessed;
                }
                candidates
                    .into_iter()
                    .find(|length| self.splits(old, *length))
                    .map_or(Reading::Nothing, Reading::Lacks)
            }
            None => {
                let Some(enters) = candidates.into_iter().find(entered) else {
                    return Reading::Nothing;
                };
                if !self.entering_is_enough
                    && self.reached(self.new.bound)
                    && !seen.contains(&self.new.bound)
                {
                    Reading::Lacks(self.new.bound)
                } else if !seen.iter().any(entered) {
                    Reading::Lacks(enters)
                } else {
                    Reading::Witnessed
                }
            }
        }
    }

    fn is_witness(&self, length: usize) -> bool {
        match &self.old {
            Some(old) => self.splits(old, length),
            None => {
                self.reached(length)
                    && ((length == self.new.bound && !self.entering_is_enough)
                        || self.new.holds(length) == Some(true))
            }
        }
    }
}

/// What the readable lengths say about the changed condition.
enum Reading {
    /// The tests pass every length the condition needs.
    Witnessed,
    /// No call passes this length, and one that did would get there.
    Lacks(usize),
    /// No length reaches the condition and tells the versions apart (a
    /// rewrite such as `> 5` -> `>= 6`, or an arm nothing can enter).
    Nothing,
}

/// The condition of the `if` / `elif` whose header is `line`, reached through
/// `if` bodies alone. `path` collects the conditions decided first and the
/// result each must have: the enclosing arms (true), the earlier arms of the
/// same chain and earlier sibling `if`s that leave (false). None when an
/// earlier statement can leave the owner in any other way (an `else` or
/// nested arm, an `assert`, a loop), because no result then tells whether a
/// call gets past it.
fn condition_on_line<'a>(
    body: &'a [Stmt],
    line: usize,
    text: &SourceText<'_>,
    path: &mut Vec<(&'a Expr, bool)>,
) -> Option<&'a Expr> {
    for stmt in body {
        let Stmt::If(found) = stmt else {
            if can_leave(std::slice::from_ref(stmt)) {
                return None;
            }
            continue;
        };
        let starts = |expr: &Expr| text.line_for_offset(usize::from(expr.range().start()));
        if starts(&found.test) == line {
            return Some(&found.test);
        }
        let depth = path.len();
        path.push((&found.test, true));
        if let Some(condition) = condition_on_line(&found.body, line, text, path) {
            return Some(condition);
        }
        path.truncate(depth);
        path.push((&found.test, false));
        if let Some(condition) = condition_on_line(&found.orelse, line, text, path) {
            return Some(condition);
        }
        path.truncate(depth);
        if found.orelse.is_empty()
            && matches!(found.body.last(), Some(Stmt::Return(_) | Stmt::Raise(_)))
        {
            path.push((&found.test, false));
        } else if can_leave(std::slice::from_ref(stmt)) {
            return None;
        }
    }
    None
}

/// Whether every statement a call runs before `start` is one that cannot
/// raise on a readable argument: a docstring, a readable length condition that
/// leaves or encloses `start`, or a plain, `str`, `list` or `tuple` copy.
fn only_plain_steps_before(body: &[Stmt], names: &[&str], start: usize) -> bool {
    body.iter()
        .take_while(|stmt| usize::from(stmt.range().start()) < start)
        .all(|stmt| match stmt {
            Stmt::Expr(expr) => matches!(expr.value.as_ref(), Expr::Constant(_)),
            Stmt::Assign(assign) => {
                matches!(assign.targets.as_slice(), [Expr::Name(_)])
                    && is_plain_copy(&assign.value, names)
            }
            Stmt::If(found) => {
                usize::from(found.test.range().start()) == start
                    || (Earlier::read(&found.test, names).is_some()
                        && if usize::from(found.range.end()) <= start {
                            can_leave(&found.body)
                        } else {
                            only_plain_steps_before(&found.body, names, start)
                                && only_plain_steps_before(&found.orelse, names, start)
                        })
            }
            _ => false,
        })
}

/// `list(name)`, `tuple(name)`, `[x for x in name]` or `[str(x) for x in name]`
/// for one of `names`.
fn is_plain_copy(value: &Expr, names: &[&str]) -> bool {
    let measured =
        |expr: &Expr| matches!(expr, Expr::Name(name) if names.contains(&name.id.as_str()));
    let only_argument = |call: &ast::ExprCall, functions: &[&str]| {
        matches!(call.func.as_ref(), Expr::Name(name) if functions.contains(&name.id.as_str()))
            && call.keywords.is_empty()
            && call.args.len() == 1
    };
    match value {
        Expr::Call(call) => only_argument(call, &["list", "tuple"]) && measured(&call.args[0]),
        Expr::ListComp(copy) => {
            let [generator] = copy.generators.as_slice() else {
                return false;
            };
            let Expr::Name(item) = &generator.target else {
                return false;
            };
            let is_item = |expr: &Expr| matches!(expr, Expr::Name(name) if name.id == item.id);
            measured(&generator.iter)
                && generator.ifs.is_empty()
                && !generator.is_async
                && match copy.elt.as_ref() {
                    Expr::Call(call) => only_argument(call, &["str"]) && is_item(&call.args[0]),
                    elt => is_item(elt),
                }
        }
        _ => false,
    }
}

/// Whether the test that makes the call may expect or handle an exception: it
/// holds a `with` or `try` block, or names a `raises` check.
pub(super) fn expects_an_exception(
    row: &CallRow,
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> bool {
    related_candidates
        .iter()
        .map(|candidate| candidate.test)
        .filter(|test| {
            test.file == row.file
                && (test.line..test.line + test.body_text.lines().count()).contains(&row.line)
        })
        .any(|test| {
            test.body_text.contains("raises")
                || test.body_text.contains("Raises")
                || test.body_text.lines().any(|line| {
                    let line = line.trim_start();
                    ["with", "async", "try"].iter().any(|word| {
                        line.strip_prefix(word).is_some_and(|rest| {
                            !rest.starts_with(|ch: char| is_python_identifier_char(ch))
                        })
                    }) && !line.starts_with("async def")
                })
        })
}

/// Whether a statement at any depth can end the call.
pub(super) fn can_leave(body: &[Stmt]) -> bool {
    let mut leaves = false;
    visit_statements(body, &mut |stmt| {
        leaves |= matches!(stmt, Stmt::Return(_) | Stmt::Raise(_) | Stmt::Assert(_));
    });
    leaves
}

/// The single binding of a local that copies a parameter item for item.
struct Build<'a> {
    parameter: &'a str,
    end: usize,
}

fn built_from<'a>(body: &'a [Stmt], local: &str) -> Option<Build<'a>> {
    let mut builds = body.iter().filter_map(|stmt| match stmt {
        Stmt::Assign(assign) => match assign.targets.as_slice() {
            [Expr::Name(target)] if target.id.as_str() == local => Some(assign),
            _ => None,
        },
        _ => None,
    });
    let (Some(assign), None) = (builds.next(), builds.next()) else {
        return None;
    };
    let end = usize::from(assign.range.end());
    match assign.value.as_ref() {
        Expr::ListComp(comprehension) => {
            let [generator] = comprehension.generators.as_slice() else {
                return None;
            };
            match &generator.iter {
                Expr::Name(iterable) if generator.ifs.is_empty() && !generator.is_async => {
                    Some(Build {
                        parameter: iterable.id.as_str(),
                        end,
                    })
                }
                _ => None,
            }
        }
        Expr::Call(call) => match (call.func.as_ref(), call.args.as_slice()) {
            (Expr::Name(function), [Expr::Name(argument)])
                if call.keywords.is_empty()
                    && matches!(function.id.as_str(), "list" | "tuple" | "sorted") =>
            {
                Some(Build {
                    parameter: argument.id.as_str(),
                    end,
                })
            }
            _ => None,
        },
        _ => None,
    }
}

/// Whether every mention of `names` in the owner body up to `end` is one that
/// leaves the sequence's length alone: `len(name)`, a read `name[...]`, the
/// iterable of a `for` or a comprehension, a truth test, a `list`, `tuple` or
/// `sorted` copy, or the one assignment that builds a local. The mentions are
/// also counted in the text, so a position the expression walk skips (a
/// lambda default, an `except ... as name`) refuses.
fn only_measured_before(
    function: &ast::StmtFunctionDef,
    source: &str,
    names: &[&str],
    end: usize,
) -> bool {
    let is_named = |expr: &Expr| {
        matches!(expr, Expr::Name(name)
            if names.contains(&name.id.as_str()) && usize::from(name.range.start()) < end)
    };
    // The assignment that builds the local is its one allowed store.
    let mut allowed = names.len() - 1;
    visit_statements(&function.body, &mut |stmt| match stmt {
        Stmt::If(found) => allowed += usize::from(is_named(&found.test)),
        Stmt::For(found) => allowed += usize::from(is_named(&found.iter)),
        _ => {}
    });
    visit_exprs_in_statements(&function.body, &mut |expr| {
        allowed += match expr {
            Expr::Call(call) => match (call.func.as_ref(), call.args.as_slice()) {
                (Expr::Name(callee), [argument])
                    if call.keywords.is_empty()
                        && matches!(callee.id.as_str(), "len" | "list" | "tuple" | "sorted") =>
                {
                    usize::from(is_named(argument))
                }
                _ => 0,
            },
            Expr::Subscript(found) if matches!(found.ctx, ExprContext::Load) => {
                usize::from(is_named(&found.value))
            }
            Expr::UnaryOp(found) if matches!(found.op, ast::UnaryOp::Not) => {
                usize::from(is_named(&found.operand))
            }
            Expr::ListComp(found) => iterated(&found.generators, &is_named),
            Expr::SetComp(found) => iterated(&found.generators, &is_named),
            Expr::DictComp(found) => iterated(&found.generators, &is_named),
            _ => 0,
        };
    });
    let mut body = function.body.as_slice();
    if let [Stmt::Expr(first), rest @ ..] = body
        && matches!(first.value.as_ref(), Expr::Constant(constant) if matches!(constant.value, Constant::Str(_)))
    {
        body = rest;
    }
    let Some(text) = body
        .first()
        .and_then(|first| source.get(usize::from(first.range().start())..end))
    else {
        return false;
    };
    // A comment line is not code, unless a string that spans lines may hold it.
    // A comment after code still counts, which only refuses.
    let comments = !text.contains("\"\"\"") && !text.contains("'''") && !text.contains("\\\n");
    let mentions: usize = text
        .lines()
        .filter(|line| !(comments && line.trim_start().starts_with('#')))
        .map(|line| {
            line.split(|ch: char| !is_python_identifier_char(ch))
                .filter(|word| names.contains(word))
                .count()
        })
        .sum();
    mentions == allowed
}

fn iterated(generators: &[ast::Comprehension], is_named: &impl Fn(&Expr) -> bool) -> usize {
    generators
        .iter()
        .filter(|generator| is_named(&generator.iter))
        .count()
}

/// The length each call gives the parameter: a list or tuple display's item
/// count, or a plain string literal's character count.
fn row_length(row: &CallRow, parameter: &str) -> Option<usize> {
    if let Some(length) = row.lengths.get(parameter) {
        return Some(*length);
    }
    let text = python_string_literal_value(&row.bindings.get(parameter)?.value)?;
    (!text.contains(['\\', '\r'])).then(|| text.chars().count())
}

/// Boundary evidence for a changed length comparison, or None when the shape
/// is not read or no strong call passes a readable length.
pub(super) fn evidence(
    line_text: &str,
    old_line_text: Option<&str>,
    owner: &PythonOwner,
    source: &str,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
    inserted_guard: Option<usize>,
) -> Option<PythonBoundaryEvidence> {
    if !line_text.contains("len") {
        return None;
    }
    let mut guard = LengthGuard::read(line_text, old_line_text, owner, source)?;
    let module = super::super::module_parse::parse_module_shared(&owner.file, source).ok();
    let entering = inserted_guard
        .zip(module.as_deref())
        .and_then(|(line, module)| EnteringLength::read(module, line, source, owner));
    guard.entering_is_enough = entering.is_some();
    let constants = unrebound_constants(owner, related_candidates);
    let detail = strong_owner_call_rows_detail(owner, &constants, related_candidates, focus, false);
    let rows: Vec<(&CallRow, Option<usize>)> = detail
        .rows
        .iter()
        .filter(|row| !discarded_call::result_is_discarded(row, related_candidates))
        .map(|row| {
            let length = row_length(row, &guard.parameter).filter(|_| {
                !(guard.may_raise_first && expects_an_exception(row, related_candidates))
            });
            (row, length)
        })
        .collect();
    // A call that enters the added arm and gets the old value, or whose test
    // cannot see the body, tells nothing.
    let same = |row: &CallRow, length: usize| {
        guard.new.holds(length) == Some(true)
            && entering
                .as_ref()
                .is_some_and(|entering| entering.tells_nothing(owner, row, related_candidates))
    };
    let any_same = rows
        .iter()
        .any(|(row, length)| length.is_some_and(|length| same(row, length)));
    let mut seen: Vec<usize> = rows.iter().filter_map(|(_, length)| *length).collect();
    seen.sort_unstable();
    seen.dedup();
    if seen.is_empty() {
        return None;
    }
    let operand = format!("len({})", guard.parameter);
    let telling: Vec<usize> = rows
        .iter()
        .filter_map(|(row, length)| length.filter(|length| !same(row, *length)))
        .collect();
    let missing = match guard.read_calls(&telling) {
        Reading::Witnessed => None,
        Reading::Lacks(length) => Some(length),
        Reading::Nothing => return None,
    };
    let mut call_counts = BTreeMap::new();
    for row in &detail.rows {
        if row.expansion.is_none_or(|case| case.first) {
            *call_counts.entry((&row.file, row.line)).or_insert(0usize) += 1;
        }
    }
    let mut observed_calls = ObservedCalls::default();
    let mut observed_values = Vec::new();
    for (row, length) in &rows {
        let Some(length) = length else {
            continue;
        };
        observed_values.push(ValueFact {
            file: Some(row.file.clone()),
            line: row.line,
            text: row.text.clone(),
            value: format!("{operand} = {length}"),
            context: ValueContext::FunctionArgument,
        });
        if missing.is_none() && guard.is_witness(*length) && !same(row, *length) {
            let statement = (call_counts.get(&(&row.file, row.line)) == Some(&1)).then(|| {
                row.expansion
                    .and_then(|case| row.text.get(..case.statement_len))
                    .unwrap_or(&row.text)
            });
            observed_calls.record(&row.file, row.line, statement);
        }
    }
    crate::analysis::classify::sort_value_facts(&mut observed_values);
    let condition = predicate_condition(line_text);
    let Some(needed) = missing else {
        let reason = match &guard.old {
            Some(_) => format!(
                "A strong related test call passes `{}` with a length for which the old and the new condition give different results",
                guard.parameter
            ),
            None if guard.entering_is_enough => format!(
                "A strong related test call passes `{}` with a length for which the added `{condition}` holds",
                guard.parameter
            ),
            None => format!(
                "Strong related test calls pass `{}` with a length at the bound of `{condition}` and with one for which it holds",
                guard.parameter
            ),
        };
        return Some(PythonBoundaryEvidence {
            activation: BoundaryActivation::Observed,
            observed_calls,
            discriminator: Some(format!("{operand} == {}", guard.new.bound)),
            observed_values,
            reason,
        });
    };
    let channel = setup_side::setup_side_owner_channel(owner, related_candidates);
    let unread = detail.gaps || rows.iter().any(|(_, length)| length.is_none());
    let list = seen
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    let already = (any_same && seen.contains(&needed))
        || entering
            .as_ref()
            .is_some_and(EnteringLength::helps_no_length);
    let reason = if let Some(channel) = &channel {
        format!(
            "{channel}, so static evidence cannot determine whether a call there reaches the changed boundary of `{condition}`"
        )
    } else if unread {
        format!(
            "Some strong related calls have unresolved inputs, so static evidence cannot determine whether they reach the changed boundary of `{condition}`; of the calls it can read, none passes {operand} equal to {needed} (observed: {list})"
        )
    } else if already {
        format!(
            "static evidence finds no length for which the added `{condition}` holds and changes what a test checks; observed {operand} values: {list}"
        )
    } else {
        format!(
            "No strong related test call places {operand} equal to {needed}; observed {operand} values: {list}"
        )
    };
    Some(PythonBoundaryEvidence {
        activation: BoundaryActivation::Missing,
        observed_calls: ObservedCalls::default(),
        discriminator: (channel.is_none() && !unread && !already)
            .then(|| format!("{operand} == {needed}")),
        observed_values,
        reason,
    })
}
