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
//! - the one rebinding a parameter may have is an earlier statement of the
//!   owner body that fills in a missing value (`if items is None: items = []`,
//!   `items = items or []`), which leaves a sequence's length alone (#22304);
//! - every earlier mention of either name reads it in a way that cannot
//!   change its length;
//! - no loop, `try`, `with` or nested scope encloses the condition, and the
//!   builtins the shape names are not rebound.
//!
//! On a changed line a call is a witness when the old and the new comparison
//! give its length different results. When the setup changes too, place
//! the same call in each version before comparing the results (#22360).
//! An added condition has no old result:
//! the tests must then pass both the length at the bound and one for which
//! the condition holds, because the bound alone may leave the new arm unrun.
//! Unless the diff inserts the whole arm or function, the body may be old code,
//! so a length that gets to the condition and stays out is needed too: it alone
//! may read differently. The bound of `<` and `>` is one. A call passing one in
//! a test that may expect an exception, or asserted empty, settles it. Every missing length is
//! named at once (#21998).
//! When the diff inserts the whole arm and the comparison is strict, the length
//! at the bound runs the old code, so only one that enters is needed (#21929).
//!
//! Static evidence only: this counts literals, it does not run the test.

use super::guarded_rebinding::owner_function;
use super::inserted_guard::{EnteringLength, Filled};
use super::{
    AddedCode, BoundaryActivation, CallRow, ObservedCalls, PythonBoundaryEvidence, call_form,
    candidate_call_names, candidate_call_rows, discarded_call, predicate_condition, setup_side,
    strong_owner_call_rows_detail, test_body_after_header, unrebound_constants,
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
use crate::analysis::language::python::test_activation::never_runs;
use crate::analysis::language::python::{OwnerKind, PythonOwner, PythonTest};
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
        return distinct_literal_count(&keys);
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

/// Distinct scalar literals under Python equality; None when any element is unread.
fn distinct_literal_elements(source: &str, elements: &[Expr]) -> Option<usize> {
    let mut values: Vec<String> = Vec::new();
    for element in elements {
        if matches!(element, Expr::Starred(_)) {
            return None;
        }
        values.push(super::literal_value(expr_source(source, element)?)?);
    }
    distinct_literal_count(&values)
}

/// Count distinct literal values; `None` when equality is unknown between two strings.
fn distinct_literal_count(values: &[String]) -> Option<usize> {
    use super::super::discriminators::python_string_literal_value;
    for value in values {
        if python_string_literal_value(value).is_some_and(|body| body.contains('\\')) {
            return None;
        }
    }
    let mut distinct: Vec<String> = Vec::new();
    'next_value: for value in values {
        for existing in &distinct {
            match super::literals_equal(existing, value) {
                Some(true) => continue 'next_value,
                None if literals_collide_unknown_strings(existing, value) => return None,
                Some(false) | None => {}
            }
        }
        distinct.push(value.clone());
    }
    Some(distinct.len())
}

fn literals_collide_unknown_strings(left: &str, right: &str) -> bool {
    use super::super::discriminators::python_string_literal_value;
    python_string_literal_value(left).is_some()
        && python_string_literal_value(right).is_some()
        && super::literals_equal(left, right).is_none()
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

mod added_flag;
mod changed_input;
pub(super) use added_flag::AddedFlag;

/// An earlier condition over the same length that decides whether the changed
/// one is reached.
#[derive(Clone, Debug, PartialEq, Eq)]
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

    fn takes(&self, length: usize) -> Option<bool> {
        match self {
            Self::Compared(test) => test.holds(length),
            Self::NonEmpty => Some(length > 0),
            Self::Empty => Some(length == 0),
        }
    }
}

/// The changed condition, its place in the owner and the parameter whose
/// length it reads.
struct LengthGuard {
    new: LengthTest,
    old: Option<LengthTest>,
    parameter: String,
    /// For a paired comparison only, a leading `ys = xs[n:]` drops up to n items.
    suffix_start: Option<usize>,
    /// A leading sorted copy also requires comparable items on this call.
    sorts: bool,
    /// The return selected by a false or true comparison in this version.
    returns: Option<[super::super::doctest_eval::Value; 2]>,
    /// Each condition on the way to the changed one, and the result it must
    /// have for a call to get there.
    earlier: Vec<(Earlier, bool)>,
    /// A step above the condition may raise (`int(x)`, `n += 1`), so a test
    /// that expects an exception may never get to the condition.
    may_raise_first: bool,
    /// The length `None` gets when the owner fills it in. Unknown when a
    /// statement above names the parameter too: `None` may raise there.
    length_of_none: Option<usize>,
    /// The value the owner fills in, and whether an empty sequence gets it too.
    filled: Option<(Expr, bool)>,
    /// A step between the fill and the condition reads the filled-in value and
    /// may raise (`xs[0]`).
    may_raise_on_fill: bool,
    /// Some code below the condition and outside its body may raise, so a call
    /// that stays out may have no result to assert.
    out_may_raise: bool,
    /// The diff inserts the whole arm and its comparison is strict, so the
    /// length at the bound runs the old code (`inserted_guard.rs`, #21929).
    entering_is_enough: bool,
    /// The diff adds the arm or its whole function, so no old code is behind
    /// the condition.
    arm_is_new: bool,
    /// The lengths of calls that settle the side that stays out without a
    /// strong assertion: in a test that may expect an exception, or asserted
    /// empty (`assert f(x) is None`). Such a length often has no other test.
    /// They waive only that requirement, never the bound or an entering length.
    settled: Vec<usize>,
    /// A test that may expect an exception passes a length that is not read.
    settled_unread: bool,
}

/// The condition text of a line that is exactly one `if` / `elif` header.
fn header_condition(line: &str) -> Option<Expr> {
    let line = super::super::truthiness_swap::strip_trailing_comment(line).trim();
    let condition = line
        .strip_prefix("if ")
        .or_else(|| line.strip_prefix("elif "))?;
    parse_expression(condition.trim_end().strip_suffix(':')?)
}

/// Whether an old line tested nothing (`return total`, `else:`), so the new
/// line adds a condition where none was.
fn holds_no_condition(line: &str) -> bool {
    let line = super::super::truthiness_swap::strip_trailing_comment(line).trim();
    line == "else:"
        || (!line.contains(['<', '>', ':'])
            && !line.contains("==")
            && !line.contains("!=")
            && !line
                .split(|ch: char| !is_python_identifier_char(ch))
                .any(|word| {
                    matches!(
                        word,
                        "if" | "elif" | "else" | "and" | "or" | "not" | "in" | "is" | "len"
                    )
                }))
}

impl LengthGuard {
    fn read(
        line_text: &str,
        old_line_text: Option<&str>,
        owner: &PythonOwner,
        source: &str,
        paired: bool,
    ) -> Option<Self> {
        let new =
            LengthTest::read(&header_condition(line_text)?).filter(LengthTest::is_relational)?;
        let old = match old_line_text.filter(|old| !old.trim().is_empty()) {
            Some(old) if holds_no_condition(old) => None,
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
        let suffix = paired
            .then(|| changed_input::suffix(function, condition, &new.name))
            .flatten();
        let mut sorts = false;
        let parameter = if let Some((input, _)) = suffix {
            parameters.contains(&input).then_some(input)?
        } else if parameters.contains(&new.name.as_str()) {
            new.name.as_str()
        } else {
            let build = built_from(&function.body, &new.name)?;
            if !parameters.contains(&build.parameter)
                || build.end > usize::from(condition.range().start())
            {
                return None;
            }
            // A read such as `n = len(ys)` before `ys = list(xs)` fails
            // even if both statements look like ordinary measurements.
            if paired {
                let start = usize::from(below_docstring(&function.body).first()?.range().start());
                if mentions(source.get(start..build.end)?, &[&new.name]) != 1 {
                    return None;
                }
                sorts = build.sorts
                    && matches!(
                        below_docstring(&function.body),
                        [Stmt::Assign(_), Stmt::If(guard), ..]
                            if guard.test.range() == condition.range()
                    );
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
        let start = usize::from(condition.range().start());
        let fill = Fill::read(&function.body, parameter, start);
        // A recognized suffix is itself the entire preceding body.
        if suffix.is_none()
            && !only_measured_before(
                function,
                source,
                &names,
                fill.as_ref(),
                usize::from(condition.range().end()),
            )
        {
            return None;
        }
        let earlier = path
            .into_iter()
            .map(|(test, needed)| Some((Earlier::read(test, &names)?, needed)))
            .collect::<Option<_>>()?;
        // `print`, or a logger the module itself gets from `logging`. Another
        // object with a `debug` method may raise.
        let reporter = |name: &str| {
            if name == "print" {
                return builtin_ok(name);
            }
            let from_logging = |name: &str| {
                module_bindings.bound_once(name)
                    && (imports_logging(&module.body, name) || gets_logger(&module.body, name))
            };
            from_logging("logging")
                && from_logging(name)
                && !bound.iter().any(|local| local == name)
                && !parameters.contains(&name)
                && !LOG_METHODS
                    .iter()
                    .any(|method| module_bindings.may_assign_attribute(method))
        };
        let reports = |value: &Expr| {
            // For a changed producer the report itself must be reached and
            // complete. A logger may require arguments or be replaced.
            let known = |name: &str| reporter(name) && (!paired || name == "print");
            let ready =
                |name: &str| !paired || changed_input::assigned_before(function, value, name);
            only_reports(value, &names, &known, &ready)
        };
        // Below the condition the name may hold another value.
        let reports_below = |value: &Expr| only_reports(value, &[], &reporter, &|_| true);
        let above_the_fill = below_docstring(&function.body).first().zip(fill.as_ref());
        let length_of_none = above_the_fill.and_then(|(first, fill)| {
            let above = source.get(usize::from(first.range().start())..fill.start)?;
            let named = mentions(above, &[parameter]) > 0;
            (!named).then_some(fill.length)
        });
        let may_raise_on_fill = fill.as_ref().is_some_and(|fill| {
            function.body.iter().any(|stmt| {
                let range = usize::from(stmt.range().start())..usize::from(stmt.range().end());
                range.start > fill.start
                    && range.start < start
                    && source
                        .get(range.start..range.end.min(start))
                        .is_none_or(|text| mentions(text, &names) > 0)
                    && !only_plain_steps_before(
                        std::slice::from_ref(stmt),
                        &names,
                        None,
                        &reports,
                        start,
                    )
            })
        });
        let may_raise_first = suffix.is_none()
            && (!only_plain_steps_before(&function.body, &names, fill.as_ref(), &reports, start)
                || !builtin_ok("str"));
        let condition_start = condition.range().start();
        let mut arm = None;
        visit_statements(&function.body, &mut |stmt| {
            if let Stmt::If(each) = stmt
                && each.test.range() == condition.range()
            {
                arm = each
                    .body
                    .first()
                    .zip(each.body.last())
                    .map(|(first, last)| first.range().start()..last.range().end());
            }
        });
        let mut out_may_raise = false;
        visit_statements(&function.body, &mut |stmt| {
            let start = stmt.range().start();
            out_may_raise |= start > condition_start
                && !arm.as_ref().is_some_and(|arm| arm.contains(&start))
                && !cannot_raise(stmt, &reports_below);
        });
        Some(Self {
            parameter: parameter.to_string(),
            suffix_start: suffix.map(|(_, start)| start),
            sorts,
            returns: paired
                .then(|| changed_input::returns(function, condition))
                .flatten(),
            new,
            old,
            earlier,
            may_raise_first,
            length_of_none,
            filled: fill.map(|fill| (fill.value.clone(), fill.replaces_empty)),
            may_raise_on_fill,
            out_may_raise,
            entering_is_enough: false,
            arm_is_new: false,
            settled: Vec::new(),
            settled_unread: false,
        })
    }

    /// The value the owner puts in place of the one the call passes.
    fn replacement(&self, row: &CallRow, length: usize) -> Option<&Expr> {
        let (value, replaces_empty) = self.filled.as_ref()?;
        (passes_none(row, &self.parameter) || (*replaces_empty && length == 0)).then_some(value)
    }

    fn reached(&self, length: usize) -> bool {
        self.earlier
            .iter()
            // An unsupported comparison cannot establish either path.
            .all(|(earlier, needed)| earlier.takes(length) == Some(*needed))
    }

    fn stays_out(&self, length: usize) -> bool {
        self.reached(length) && self.new.holds(length) == Some(false)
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
        let stays_out = |length: &usize| self.stays_out(*length);
        match &self.old {
            Some(old) => {
                if seen.iter().any(|length| self.splits(old, *length)) {
                    return Reading::Witnessed;
                }
                candidates
                    .into_iter()
                    .find(|length| self.splits(old, *length))
                    .map_or(Reading::Nothing, |length| Reading::Lacks(vec![length]))
            }
            None => {
                let Some(enters) = candidates.into_iter().find(entered) else {
                    return Reading::Nothing;
                };
                let mut lacking = Vec::new();
                if !self.entering_is_enough
                    && self.reached(self.new.bound)
                    && !seen.contains(&self.new.bound)
                {
                    lacking.push(self.new.bound);
                }
                if !seen.iter().chain(&lacking).any(entered) {
                    lacking.push(enters);
                }
                if !self.arm_is_new
                    && !self.settled_unread
                    && !seen
                        .iter()
                        .chain(&lacking)
                        .chain(&self.settled)
                        .any(stays_out)
                {
                    lacking.extend(self.candidates().into_iter().find(stays_out));
                }
                if lacking.is_empty() {
                    Reading::Witnessed
                } else {
                    Reading::Lacks(lacking)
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
                        || self.new.holds(length) == Some(true)
                        || !self.arm_is_new)
            }
        }
    }
}

/// What the readable lengths say about the changed condition.
enum Reading {
    /// The tests pass every length the condition needs.
    Witnessed,
    /// No call passes these lengths, and calls passing all of them are what
    /// the condition still needs. One or two.
    Lacks(Vec<usize>),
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
/// leaves or encloses `start`, a literal (`total = 0`, `found = []`), a
/// `print` or logger call, `n = len(name)`, the statement that fills in a
/// missing value, or a plain, `str`, `list` or `tuple` copy.
fn only_plain_steps_before(
    body: &[Stmt],
    names: &[&str],
    fill: Option<&Fill>,
    reports: &impl Fn(&Expr) -> bool,
    start: usize,
) -> bool {
    body.iter()
        .take_while(|stmt| usize::from(stmt.range().start()) < start)
        .all(|stmt| match stmt {
            stmt if fill.is_some_and(|fill| fill.start == usize::from(stmt.range().start())) => {
                true
            }
            Stmt::Expr(expr) => {
                matches!(expr.value.as_ref(), Expr::Constant(_)) || reports(&expr.value)
            }
            Stmt::Assign(assign) => {
                matches!(assign.targets.as_slice(), [Expr::Name(_)])
                    && (is_plain_copy(&assign.value, names)
                        || is_plain_start(&assign.value)
                        || measured_name(&assign.value).is_some_and(|name| names.contains(&name)))
            }
            Stmt::If(found) => {
                usize::from(found.test.range().start()) == start
                    || (Earlier::read(&found.test, names).is_some()
                        && if usize::from(found.range.end()) <= start {
                            can_leave(&found.body)
                        } else {
                            only_plain_steps_before(&found.body, names, fill, reports, start)
                                && only_plain_steps_before(
                                    &found.orelse,
                                    names,
                                    fill,
                                    reports,
                                    start,
                                )
                        })
            }
            _ => false,
        })
}

const LOG_METHODS: [&str; 5] = ["debug", "info", "warning", "error", "critical"];

/// Whether the module holds `import logging` and `name` is `logging`.
fn imports_logging(body: &[Stmt], name: &str) -> bool {
    name == "logging"
        && body.iter().any(|stmt| {
            matches!(stmt, Stmt::Import(import) if import.names.iter().any(|alias| {
                alias.name.as_str() == "logging" && alias.asname.is_none()
            }))
        })
}

/// Whether the module holds `name = logging.getLogger(...)`.
fn gets_logger(body: &[Stmt], name: &str) -> bool {
    body.iter().any(|stmt| {
        matches!(stmt, Stmt::Assign(assign)
            if matches!(assign.targets.as_slice(), [Expr::Name(target)] if target.id.as_str() == name)
                && matches!(assign.value.as_ref(), Expr::Call(call)
                    if matches!(call.func.as_ref(), Expr::Attribute(found)
                        if found.attr.as_str() == "getLogger"
                            && matches!(found.value.as_ref(), Expr::Name(module)
                                if module.id.as_str() == "logging"))))
    })
}

/// `print(...)`, or a call of a standard logger, on plain arguments: it does
/// not raise in practice (`logging` catches a bad format itself). An argument
/// whose own string conversion raises is not told apart. `reporter` tells
/// whether a name is `print` or such a logger.
fn only_reports(
    value: &Expr,
    names: &[&str],
    reporter: &impl Fn(&str) -> bool,
    ready: &impl Fn(&str) -> bool,
) -> bool {
    fn plain(expr: &Expr, names: &[&str], ready: &impl Fn(&str) -> bool) -> bool {
        match expr {
            Expr::Constant(_) => true,
            Expr::Name(name) => ready(name.id.as_str()),
            Expr::JoinedStr(text) => text.values.iter().all(|part| match part {
                Expr::FormattedValue(field) => {
                    field.format_spec.is_none() && plain(&field.value, names, ready)
                }
                part => plain(part, names, ready),
            }),
            _ => measured_name(expr).is_some_and(|name| names.contains(&name)),
        }
    }
    let Expr::Call(call) = value else {
        return false;
    };
    let reports = match call.func.as_ref() {
        Expr::Name(function) => function.id.as_str() == "print" && reporter("print"),
        Expr::Attribute(method) => {
            matches!(method.value.as_ref(), Expr::Name(logger)
                if logger.id.as_str() != "print" && reporter(logger.id.as_str()))
                && LOG_METHODS.contains(&method.attr.as_str())
        }
        _ => false,
    };
    reports
        && call.keywords.is_empty()
        && call
            .args
            .iter()
            .all(|argument| plain(argument, names, ready))
}

/// A constant or an empty display.
fn is_plain_start(value: &Expr) -> bool {
    match value {
        Expr::Constant(_) => true,
        Expr::List(list) => list.elts.is_empty(),
        Expr::Tuple(tuple) => tuple.elts.is_empty(),
        Expr::Dict(dict) => dict.keys.is_empty() && dict.values.is_empty(),
        _ => false,
    }
}

/// Whether a statement, without its nested blocks, plainly cannot raise. False
/// for anything not listed: a call, an index or arithmetic may.
fn cannot_raise(stmt: &Stmt, reports: &impl Fn(&Expr) -> bool) -> bool {
    fn plain(expr: &Expr) -> bool {
        match expr {
            Expr::Constant(_) | Expr::Name(_) => true,
            Expr::List(list) => list.elts.iter().all(plain),
            Expr::Tuple(tuple) => tuple.elts.iter().all(plain),
            _ => false,
        }
    }
    match stmt {
        Stmt::Pass(_) | Stmt::Break(_) | Stmt::Continue(_) => true,
        Stmt::Return(result) => result.value.as_deref().is_none_or(plain),
        Stmt::Expr(alone) => plain(&alone.value) || reports(&alone.value),
        Stmt::Assign(assign) => {
            plain(&assign.value)
                && assign
                    .targets
                    .iter()
                    .all(|target| matches!(target, Expr::Name(_)))
        }
        Stmt::If(each) => plain(&each.test) || LengthTest::read(&each.test).is_some(),
        _ => false,
    }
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
                    // In `[str(str) for str in xs]` the item replaces the builtin.
                    Expr::Call(call) => {
                        item.id.as_str() != "str"
                            && only_argument(call, &["str"])
                            && is_item(&call.args[0])
                    }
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
        .any(may_expect_an_exception)
}

/// The lines on which `test` calls the owner, by one of `names`, in an
/// assertion that this call itself gives an empty result. A line that holds
/// another call by such a name is left out: a row knows only its line.
fn lines_asserted_empty(test: &PythonTest, names: &[String]) -> Vec<usize> {
    let Ok(Mod::Module(module)) = parse_module_result(&test.file, &test.body_text) else {
        return Vec::new();
    };
    let named_line = |expr: &Expr| -> Option<usize> {
        let Expr::Call(call) = expr else {
            return None;
        };
        let called = match call.func.as_ref() {
            Expr::Name(name) => name.id.as_str(),
            Expr::Attribute(name) => name.attr.as_str(),
            _ => return None,
        };
        let named = names
            .iter()
            .any(|name| name.rsplit('.').next() == Some(called));
        let before = test.body_text.get(..usize::from(call.func.end()))?;
        named.then(|| test.line + before.matches('\n').count())
    };
    let mut called = Vec::new();
    visit_exprs_in_statements(&module.body, &mut |expr| called.extend(named_line(expr)));
    let mut lines = Vec::new();
    for stmt in &module.body {
        let body = match stmt {
            Stmt::FunctionDef(function) => function.body.as_slice(),
            Stmt::AsyncFunctionDef(function) => function.body.as_slice(),
            _ => continue,
        };
        visit_statements_that_run(body, &mut |stmt| {
            lines.extend(value_asserted_empty(stmt).and_then(named_line));
        });
    }
    lines.retain(|line| called.iter().filter(|other| *other == line).count() == 1);
    lines
}

/// Visit the statements of a test body no condition, empty loop or uncalled
/// nested function can keep from running.
fn visit_statements_that_run<'a>(body: &'a [Stmt], visit: &mut impl FnMut(&'a Stmt)) {
    for stmt in body {
        visit(stmt);
        // A `with` or `try` block is read by `may_expect_an_exception`.
        if let Stmt::For(each) = stmt {
            let items = match each.iter.as_ref() {
                Expr::List(list) => list.elts.as_slice(),
                Expr::Tuple(tuple) => tuple.elts.as_slice(),
                _ => continue,
            };
            if items.iter().any(|item| !matches!(item, Expr::Starred(_))) {
                visit_statements_that_run(&each.body, visit);
            }
        }
    }
}

/// `value` in `assert value is None`, `assert not value`,
/// `self.assertIsNone(value)` or `self.assertFalse(value)`.
fn value_asserted_empty(stmt: &Stmt) -> Option<&Expr> {
    let value = match stmt {
        Stmt::Assert(assert) => match assert.test.as_ref() {
            Expr::UnaryOp(not) if not.op == ast::UnaryOp::Not => not.operand.as_ref(),
            Expr::Compare(is)
                if is.ops.as_slice() == [CmpOp::Is] && is.comparators.iter().all(is_none) =>
            {
                is.left.as_ref()
            }
            _ => return None,
        },
        Stmt::Expr(check) => {
            let Expr::Call(call) = check.value.as_ref() else {
                return None;
            };
            match (call.func.as_ref(), call.args.first()) {
                (Expr::Attribute(check), Some(value))
                    if ["assertIsNone", "assertFalse"].contains(&check.attr.as_str()) =>
                {
                    value
                }
                _ => return None,
            }
        }
        _ => return None,
    };
    match value {
        Expr::Await(wait) => Some(wait.value.as_ref()),
        value => Some(value),
    }
}

fn may_expect_an_exception(test: &PythonTest) -> bool {
    test.body_text.contains("raises")
        || test.body_text.contains("Raises")
        || test.body_text.lines().any(|line| {
            let line = line.trim_start();
            ["with", "async", "try"].iter().any(|word| {
                line.strip_prefix(word)
                    .is_some_and(|rest| !rest.starts_with(|ch: char| is_python_identifier_char(ch)))
            }) && !line.starts_with("async def")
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
    sorts: bool,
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
                        sorts: false,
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
                    sorts: function.id.as_str() == "sorted",
                })
            }
            _ => None,
        },
        _ => None,
    }
}

/// The statement of the owner body that gives a parameter a value when the
/// call passes none: `if p is None: p = []`, `if not p: p = []` or
/// `p = p or []`. It leaves the length of a sequence the call does pass alone.
struct Fill<'a> {
    start: usize,
    value: &'a Expr,
    /// The length of the value filled in.
    length: usize,
    /// An empty sequence is replaced as well as `None`.
    replaces_empty: bool,
    /// How often the statement names the parameter in a way
    /// `only_measured_before` does not already allow.
    mentions: usize,
}

impl<'a> Fill<'a> {
    /// The first such statement for `parameter` that starts above `before`.
    fn read(body: &'a [Stmt], parameter: &str, before: usize) -> Option<Self> {
        let named = |expr: &Expr| matches!(expr, Expr::Name(name) if name.id.as_str() == parameter);
        let stored = |stmt: &'a Stmt| match stmt {
            Stmt::Assign(assign) => match assign.targets.as_slice() {
                [target] if named(target) => {
                    Some((assign.value.as_ref(), filled_length(&assign.value)?))
                }
                _ => None,
            },
            _ => None,
        };
        body.iter()
            .take_while(|stmt| usize::from(stmt.range().start()) < before)
            .find_map(|stmt| {
                let (value, length, replaces_empty, mentions) = match stmt {
                    Stmt::If(found) if found.orelse.is_empty() => {
                        let [only] = found.body.as_slice() else {
                            return None;
                        };
                        let (value, length) = stored(only)?;
                        match found.test.as_ref() {
                            Expr::Compare(is)
                                if is.ops.as_slice() == [CmpOp::Is]
                                    && named(&is.left)
                                    && is.comparators.iter().all(is_none) =>
                            {
                                (value, length, false, 2)
                            }
                            // An empty sequence is replaced too, so only an
                            // empty value keeps its length.
                            Expr::UnaryOp(not)
                                if not.op == ast::UnaryOp::Not
                                    && named(&not.operand)
                                    && length == 0 =>
                            {
                                (value, length, true, 1)
                            }
                            _ => return None,
                        }
                    }
                    Stmt::Assign(assign) => {
                        let ([target], Expr::BoolOp(or)) =
                            (assign.targets.as_slice(), assign.value.as_ref())
                        else {
                            return None;
                        };
                        match or.values.as_slice() {
                            [first, second]
                                if or.op == ast::BoolOp::Or
                                    && named(target)
                                    && named(first)
                                    && filled_length(second) == Some(0) =>
                            {
                                (second, 0, true, 2)
                            }
                            _ => return None,
                        }
                    }
                    _ => return None,
                };
                Some(Self {
                    start: usize::from(stmt.range().start()),
                    value,
                    length,
                    replaces_empty,
                    mentions,
                })
            })
    }
}

fn is_none(expr: &Expr) -> bool {
    matches!(expr, Expr::Constant(constant) if constant.value.is_none())
}

/// The length of a list, tuple or string display of plain items, or of `list()`
/// or `tuple()`.
fn filled_length(value: &Expr) -> Option<usize> {
    let plain = |items: &[Expr]| {
        items
            .iter()
            .all(|item| matches!(item, Expr::Constant(_)))
            .then_some(items.len())
    };
    match value {
        Expr::List(list) => plain(&list.elts),
        Expr::Tuple(tuple) => plain(&tuple.elts),
        Expr::Constant(constant) => match &constant.value {
            Constant::Str(text) => Some(text.chars().count()),
            _ => None,
        },
        Expr::Call(call) => (matches!(call.func.as_ref(), Expr::Name(name)
            if matches!(name.id.as_str(), "list" | "tuple"))
            && call.args.is_empty()
            && call.keywords.is_empty())
        .then_some(0),
        _ => None,
    }
}

fn below_docstring(body: &[Stmt]) -> &[Stmt] {
    match body {
        [Stmt::Expr(first), rest @ ..]
            if matches!(first.value.as_ref(), Expr::Constant(constant)
                if matches!(constant.value, Constant::Str(_))) =>
        {
            rest
        }
        _ => body,
    }
}

/// Whether every mention of `names` in the owner body up to `end` is one that
/// leaves the sequence's length alone: `len(name)`, a read `name[...]`, the
/// iterable of a `for` or a comprehension, a truth test, a `list`, `tuple` or
/// `sorted` copy, the one assignment that builds a local, or the statement that
/// fills in a missing value. The mentions are
/// also counted in the text, so a position the expression walk skips (a
/// lambda default, an `except ... as name`) refuses.
fn only_measured_before(
    function: &ast::StmtFunctionDef,
    source: &str,
    names: &[&str],
    fill: Option<&Fill>,
    end: usize,
) -> bool {
    let is_named = |expr: &Expr| {
        matches!(expr, Expr::Name(name)
            if names.contains(&name.id.as_str()) && usize::from(name.range.start()) < end)
    };
    // The assignment that builds the local is its one allowed store.
    let mut allowed = names.len() - 1 + fill.map_or(0, |fill| fill.mentions);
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
    let Some(text) = below_docstring(&function.body)
        .first()
        .and_then(|first| source.get(usize::from(first.range().start())..end))
    else {
        return false;
    };
    mentions(text, names) == allowed
}

/// How often `text` holds one of `names` as a word.
fn mentions(text: &str, names: &[&str]) -> usize {
    // A comment line is not code, unless a string that spans lines may hold it.
    // A comment after code still counts, which only refuses.
    let comments = !text.contains("\"\"\"") && !text.contains("'''") && !text.contains("\\\n");
    text.lines()
        .filter(|line| !(comments && line.trim_start().starts_with('#')))
        .map(|line| {
            line.split(|ch: char| !is_python_identifier_char(ch))
                .filter(|word| names.contains(word))
                .count()
        })
        .sum()
}

fn iterated(generators: &[ast::Comprehension], is_named: &impl Fn(&Expr) -> bool) -> usize {
    generators
        .iter()
        .filter(|generator| is_named(&generator.iter))
        .count()
}

fn passes_none(row: &CallRow, parameter: &str) -> bool {
    row.bindings
        .get(parameter)
        .is_some_and(|binding| binding.value == "None")
}

/// The length each call gives the parameter: a list or tuple display's item
/// count, a plain string literal's character count, or for `None`, passed or
/// the default, the length the owner fills in.
fn row_length(row: &CallRow, parameter: &str, length_of_none: Option<usize>) -> Option<usize> {
    if let Some(length) = row.lengths.get(parameter) {
        return Some(*length);
    }
    if passes_none(row, parameter) {
        return length_of_none;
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
    added: AddedCode<'_>,
) -> Option<PythonBoundaryEvidence> {
    if !line_text.contains("len") {
        return None;
    }
    let previous = added
        .previous_length
        .filter(|_| !added.all_new && added.wrapped.is_none());
    let guard = LengthGuard::read(line_text, old_line_text, owner, source, previous.is_some());
    if let Some(previous) = previous
        && let Some(read) = changed_input::evidence(
            (old_line_text, line_text),
            previous,
            (owner, source),
            guard.as_ref(),
            related_candidates,
            focus,
        )
    {
        return Some(read);
    }
    // A suffix may only be consumed by the comparison above. An
    // unrelated edit elsewhere cannot enable it on an unchanged setup.
    let mut guard = guard.filter(|g| g.suffix_start.is_none())?;
    let module = super::super::module_parse::parse_module_shared(&owner.file, source).ok();
    let entering = added
        .arm
        .zip(module.as_deref())
        .and_then(|(line, module)| EnteringLength::read(module, line, source, owner));
    guard.entering_is_enough = entering.is_some();
    guard.arm_is_new = added.all_new;
    let constants = unrebound_constants(owner, related_candidates);
    let detail =
        strong_owner_call_rows_detail(owner, &constants, related_candidates, focus, false, None);
    let rows: Vec<(&CallRow, Option<usize>)> = detail
        .rows
        .iter()
        .zip(discarded_call::unread_results(
            &detail.rows,
            related_candidates,
            discarded_call::ReturnShape::default(),
        ))
        .filter_map(|(row, discarded)| (!discarded).then_some(row))
        .map(|row| {
            let length = row_length(row, &guard.parameter, guard.length_of_none).filter(|_| {
                !(guard.may_raise_first && expects_an_exception(row, related_candidates))
            });
            (row, length)
        })
        .collect();
    let mut raised_on_fill = Vec::new();
    if !guard.arm_is_new
        && let Some((method_call, skip)) = call_form(owner)
    {
        for candidate in related_candidates
            .iter()
            .filter(|candidate| never_runs(candidate.test).is_none())
        {
            // The exception comes from above the condition when the side that
            // stays out cannot raise. That side then has a result to assert.
            let raises = may_expect_an_exception(candidate.test)
                && (!guard.may_raise_first || guard.out_may_raise);
            let empty = lines_asserted_empty(
                candidate.test,
                &candidate_call_names(owner, candidate, method_call),
            );
            // A gap beside an unread call is a call that gave no row. An unread
            // argument of a call with a row may be another parameter's.
            let (rows, gaps, unread) =
                candidate_call_rows(owner, &constants, candidate, method_call, skip, false, None);
            guard.settled_unread |= raises && gaps && unread;
            for row in &rows {
                match row_length(row, &guard.parameter, guard.length_of_none) {
                    Some(length) if empty.contains(&row.line) => guard.settled.push(length),
                    // The value filled in may raise above the condition.
                    Some(length)
                        if raises
                            && guard.may_raise_on_fill
                            && passes_none(row, &guard.parameter) =>
                    {
                        raised_on_fill.push(length)
                    }
                    Some(length) if raises => guard.settled.push(length),
                    // `len(None)` raises, so `None` of no known length does
                    // not count as one that stays out.
                    None if raises && !passes_none(row, &guard.parameter) => {
                        guard.settled_unread = true;
                    }
                    _ => {}
                }
            }
        }
    }
    // A call that enters the added arm and gets the old value, or whose test
    // cannot see the body, tells nothing.
    let same = |row: &CallRow, length: usize| {
        guard.new.holds(length) == Some(true)
            && entering.as_ref().is_some_and(|entering| {
                let filled = guard.filled.is_some().then(|| Filled {
                    parameter: &guard.parameter,
                    value: guard.replacement(row, length),
                });
                entering.tells_nothing(owner, row, filled, related_candidates)
            })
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
        Reading::Lacks(lengths) => Some(lengths),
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
            None if !guard.arm_is_new => format!(
                "Strong related test calls pass `{}` with lengths on both sides of the added `{condition}`",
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
    let unread = detail.gaps
        || rows.iter().any(|(_, length)| length.is_none())
        || needed.iter().any(|length| raised_on_fill.contains(length));
    let list = seen
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    let equal_to = needed
        .iter()
        .map(|length| format!("equal to {length}"))
        .collect::<Vec<_>>()
        .join(", and none ");
    let already = (any_same && needed.iter().any(|length| seen.contains(length)))
        || entering
            .as_ref()
            .is_some_and(EnteringLength::helps_no_length);
    let reason = if let Some(channel) = &channel {
        format!(
            "{channel}, so static evidence cannot determine whether a call there reaches the changed boundary of `{condition}`"
        )
    } else if unread {
        format!(
            "Some strong related calls have unresolved inputs, so static evidence cannot determine whether they reach the changed boundary of `{condition}`; of the calls it can read, none passes {operand} {equal_to} (observed: {list})"
        )
    } else if already {
        format!(
            "static evidence finds no length for which the added `{condition}` holds and changes what a test checks; observed {operand} values: {list}"
        )
    } else {
        format!(
            "No strong related test call places {operand} {equal_to}; observed {operand} values: {list}"
        )
    };
    Some(PythonBoundaryEvidence {
        activation: BoundaryActivation::Missing,
        observed_calls: ObservedCalls::default(),
        discriminator: (channel.is_none() && !unread && !already).then(|| {
            let lengths: Vec<String> = needed.iter().map(ToString::to_string).collect();
            let each = if needed.len() > 1 {
                ", one assertion each"
            } else {
                ""
            };
            format!("{operand} == {}{each}", lengths.join(" and "))
        }),
        observed_values,
        reason,
    })
}
