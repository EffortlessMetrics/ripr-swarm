//! Exception assertions that build the owner's class (#17856).
//!
//! A test reaches `__init__` or a dataclass `__post_init__` by building the
//! class (`Config(retries=-1)`), never by naming the dunder. A free function's
//! `pytest.raises` body that calls the function credits through the owner
//! name; the same body that builds the owner class did not, so a changed raise
//! in a constructor read orthogonal and the repair asked for the very
//! exception assertion the test already makes. Only the assertion the row
//! shows can credit, its body must build the class through a name bound to
//! the owner's own class, and the class must run the owner on construction
//! (see [`construction_runs_owner`]).

use super::assertion_selection::{PythonAssertionFocus, select_relevant_assertion};
use super::boundary::construction_runs_owner;
use super::related_tests::{PythonRelatedCandidate, exception_body_calls, owner_class_locals};
use super::{PythonAssertion, PythonOwner, PythonTest};
use crate::analysis::language::python::expr_full_name;
use crate::domain::{OracleKind, OracleStrength, ProbeFamily};
use rustpython_parser::ast::{self, Expr, Stmt};

pub(super) struct ConstructorRaiseCredit<'a> {
    pub(super) test: &'a PythonTest,
    pub(super) assertion: &'a PythonAssertion,
}

/// The first related test whose selected exception assertion builds the
/// owner's class inside its body, for a changed raise or guard in a
/// constructor the class runs.
pub(super) fn constructor_raise_credit<'a>(
    owner: &PythonOwner,
    owner_source: &str,
    line: usize,
    focus: &PythonAssertionFocus,
    candidates: &[PythonRelatedCandidate<'a>],
) -> Option<ConstructorRaiseCredit<'a>> {
    if !matches!(
        focus.family(),
        ProbeFamily::ErrorPath | ProbeFamily::Predicate
    ) || !construction_runs_owner(owner, owner_source)
    {
        return None;
    }
    // `Config(int("x"))` under `raises(ValueError, match="invalid literal")`
    // passes before the constructor runs: when every strong error assertion
    // expects a message the owner never raises and passes a call result as
    // an argument, building the class is not shown to reach the changed
    // raise (#18850's gate; the classifier applies it to a changed guard,
    // this applies it to a changed raise too). A pattern that matches only
    // the old message of a changed raise also withholds here: missed credit,
    // never over-credit (#18220 review).
    if matches!(focus.family(), ProbeFamily::ErrorPath)
        && super::message_pin::argument_raise::python_argument_raise_gap(
            owner,
            Some(owner_source),
            line,
            // No old line text reaches this reader, so it keeps the guard
            // reading: the changed raise's old message is not counted, which
            // withholds more, never less (#19721).
            super::message_pin::argument_raise::ChangedLine::Guard,
            candidates,
            focus,
        )
        .is_some()
    {
        return None;
    }
    let class = owner.class_path.as_str();
    candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
        .find_map(|candidate| {
            let test = candidate.test;
            if super::test_activation::activation_control(test).is_some() {
                return None;
            }
            let selected = select_relevant_assertion(&test.assertions, Some(focus)).assertion()?;
            // The gate above reads every related assertion together, so one
            // sibling assertion without an argument call turns it off. The
            // credited assertion itself must pass no call result as an
            // argument: `Config(retries=int("x"))` can raise the expected
            // error before the constructor runs. Literal arguments stay
            // eligible; an unreadable body withholds (#18220 review).
            // Another item on the `with` line
            // (`with pytest.raises(E), open(check_retries(-1)):`) runs before
            // the body and can raise the expected error itself, so only a
            // header that lists the exception assertion alone credits; an
            // unknown item count withholds (#20167).
            if selected.oracle_kind != OracleKind::ExactErrorVariant
                || selected.oracle_strength != OracleStrength::Strong
                || selected.helper_origin.is_helper()
                || selected.exception_with_items != Some(1)
                || super::message_pin::argument_raise::body_passes_a_call_result(selected)
                    != Some(false)
            {
                return None;
            }
            let body = super::message_pin::argument_raise::exception_body_statements(selected)?;
            owner_class_locals(test, owner, class)
                .iter()
                .any(|local| {
                    exception_body_calls(
                        &selected.gate_text,
                        &selected.text,
                        selected.exception_body_end,
                        local,
                    ) && body_only_builds_the_class(&body, local)
                })
                .then_some(ConstructorRaiseCredit {
                    test,
                    assertion: selected,
                })
        })
}

/// Whether the exception body is one statement that builds the class
/// through `local`: the bare call, or its result bound to a plain name
/// (annotated or not). Any other statement may raise the expected error
/// before the constructor runs (`check_retries(-1); Config(retries=-1)`) or
/// after a constructor that no longer raises, so the assertion passes with
/// or without the changed raise and is not shown to observe it (#19746 item
/// 3). Missed credit for a longer body is the fail-closed side.
fn body_only_builds_the_class(body: &[Stmt], local: &str) -> bool {
    let [statement] = body else {
        return false;
    };
    single_build_call(statement, local).is_some_and(build_arguments_are_inert)
}

/// Whether no argument of the class build can raise before the
/// constructor runs (`**kwargs` unpacking can).
fn build_arguments_are_inert(call: &ast::ExprCall) -> bool {
    call.args.iter().all(inert_argument)
        && call
            .keywords
            .iter()
            .all(|keyword| keyword.arg.is_some() && inert_argument(&keyword.value))
}

/// The class build through `local` that `statement` is: the bare call, or
/// its result bound to a plain name (annotated or not).
fn single_build_call<'s>(statement: &'s Stmt, local: &str) -> Option<&'s ast::ExprCall> {
    let value = match statement {
        Stmt::Expr(expression) => expression.value.as_ref(),
        Stmt::Assign(assign)
            if assign
                .targets
                .iter()
                .all(|target| matches!(target, Expr::Name(_))) =>
        {
            assign.value.as_ref()
        }
        // A local annotation is not evaluated (PEP 526), so
        // `config: Config = Config(...)` runs only the build.
        Stmt::AnnAssign(assign) if matches!(assign.target.as_ref(), Expr::Name(_)) => {
            assign.value.as_deref()?
        }
        _ => return None,
    };
    // `Config(...)()` calls the built object: only a plain name or dotted
    // attribute callee is the class build itself. Every argument is evaluated
    // before the constructor runs, so the caller checks that each one cannot
    // raise (`Config(retries=[0][::0])` raises before the build).
    match value {
        Expr::Call(call)
            if plain_callee(&call.func) && expr_full_name(&call.func).as_deref() == Some(local) =>
        {
            Some(call)
        }
        _ => None,
    }
}

/// What in a class-building exception assertion runs before, or beside, the
/// constructor and so withholds [`constructor_raise_credit`] (#20225). The
/// repair card names it, since a stronger `match=` alone leaves it there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RunsFirst {
    /// Another item on the `with` line (`with pytest.raises(E), open(..):`).
    WithItem,
    /// Another statement in the assertion's body.
    OtherStatement,
    /// A computed argument of the class build (`Config(int("x"))`).
    Argument,
}

/// The clauses say "the exception assertion", not `pytest.raises`: a unittest
/// test spells it `self.assertRaisesRegex`.
impl RunsFirst {
    /// What runs first, as a clause.
    pub(super) fn what(self) -> &'static str {
        match self {
            Self::WithItem => "another item on the `with` line runs before the body",
            Self::OtherStatement => {
                "another statement in the exception assertion's body runs beside the class build"
            }
            Self::Argument => {
                "an argument of the class build is computed before the constructor runs"
            }
        }
    }

    /// The edit that leaves only the build under the assertion, as a clause.
    pub(super) fn repair(self) -> &'static str {
        match self {
            Self::WithItem => {
                "move that item out of the `with` header so only the exception assertion stays on it"
            }
            Self::OtherStatement => {
                "move the other statements out of the exception assertion's body so it holds only the class build"
            }
            Self::Argument => {
                "compute that argument before the exception assertion and pass it in as a plain name"
            }
        }
    }

    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::WithItem => "with_item",
            Self::OtherStatement => "other_statement",
            Self::Argument => "argument",
        }
    }
}

/// [`constructor_raise_runs_first`] for the related test the repair
/// placement selected (file, name and, when two share them, line).
pub(super) fn placement_runs_first(
    owner: &PythonOwner,
    owner_source: &str,
    focus: &PythonAssertionFocus,
    placement: &super::related_tests::PythonRepairPlacement,
    candidates: &[PythonRelatedCandidate<'_>],
) -> Option<RunsFirst> {
    let candidate = candidates.iter().find(|candidate| {
        candidate.test.name == placement.suggested_test_name
            && super::source_utils::normalized_path(&candidate.test.file)
                == placement.suggested_test_file
            && placement
                .suggested_test_line
                .is_none_or(|line| line == candidate.test.line)
    })?;
    constructor_raise_runs_first(owner, owner_source, focus, candidate.test)
}

/// For the related test `test`, whether its selected exception assertion
/// builds the owner's class inside its body but holds other code that runs
/// first, which is why [`constructor_raise_credit`] withholds credit there.
/// `None` when the assertion does not build the class, cannot be read, or
/// has no such code.
pub(super) fn constructor_raise_runs_first(
    owner: &PythonOwner,
    owner_source: &str,
    focus: &PythonAssertionFocus,
    test: &PythonTest,
) -> Option<RunsFirst> {
    if !matches!(
        focus.family(),
        ProbeFamily::ErrorPath | ProbeFamily::Predicate
    ) || !construction_runs_owner(owner, owner_source)
    {
        return None;
    }
    let selected = select_relevant_assertion(&test.assertions, Some(focus)).assertion()?;
    if selected.oracle_kind != OracleKind::ExactErrorVariant
        || selected.oracle_strength != OracleStrength::Strong
        || selected.helper_origin.is_helper()
    {
        return None;
    }
    let body =
        super::message_pin::argument_raise::exception_body_statements(selected).or_else(|| {
            super::message_pin::argument_raise::exception_body_statements_reindented(selected)
        })?;
    let locals = owner_class_locals(test, owner, owner.class_path.as_str());
    let builds: Vec<&String> = locals
        .iter()
        .filter(|local| {
            exception_body_calls(
                &selected.gate_text,
                &selected.text,
                selected.exception_body_end,
                local,
            )
        })
        .collect();
    if builds.is_empty() {
        return None;
    }
    if selected.exception_with_items.is_some_and(|items| items > 1) {
        return Some(RunsFirst::WithItem);
    }
    if body.len() > 1
        && body.iter().any(|statement| {
            builds
                .iter()
                .any(|local| single_build_call(statement, local).is_some())
        })
    {
        return Some(RunsFirst::OtherStatement);
    }
    let [statement] = body.as_slice() else {
        return None;
    };
    builds
        .iter()
        .any(|local| {
            single_build_call(statement, local).is_some_and(|call| !build_arguments_are_inert(call))
        })
        .then_some(RunsFirst::Argument)
}

/// Whether evaluating `argument` cannot raise: a literal, a signed numeric
/// literal, a local name, or a tuple, list or dict display of those (dict
/// keys literal only, since a key must hash). A
/// subscript, attribute, operator or call can raise the expected error
/// before the constructor runs; `*args` and `**kwargs` unpacking can too.
fn inert_argument(argument: &Expr) -> bool {
    match argument {
        Expr::Constant(_) | Expr::Name(_) => true,
        Expr::UnaryOp(unary) => {
            matches!(unary.op, ast::UnaryOp::USub | ast::UnaryOp::UAdd)
                && matches!(
                    unary.operand.as_ref(),
                    Expr::Constant(constant) if matches!(
                        constant.value,
                        ast::Constant::Int(_) | ast::Constant::Float(_) | ast::Constant::Complex { .. }
                    )
                )
        }
        Expr::Tuple(tuple) => tuple.elts.iter().all(inert_argument),
        Expr::List(list) => list.elts.iter().all(inert_argument),
        Expr::Dict(dict) => {
            // A key must hash: only a literal key is known to.
            dict.keys
                .iter()
                .all(|key| matches!(key, Some(Expr::Constant(_))))
                && dict.values.iter().all(inert_argument)
        }
        _ => false,
    }
}

/// Whether `callee` is a name or a chain of attributes on a name, with no
/// call anywhere in it.
fn plain_callee(callee: &Expr) -> bool {
    match callee {
        Expr::Name(_) => true,
        Expr::Attribute(attribute) => plain_callee(&attribute.value),
        _ => false,
    }
}
