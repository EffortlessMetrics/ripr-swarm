//! Calls a check of the raised error reads (#22123).
//!
//! ```python
//! with pytest.raises(ValueError):
//!     pick(9)
//! assert pick(None) == 0
//! ```
//!
//! The first call notices that `if n < 5: raise ValueError(...)` became
//! `if n >= 5:` when only one side of the condition raises. When the other side
//! may raise too (`raise ValueError("big")` in the arm, `raise ValueError("small")`
//! below it), the check can pass on both versions, so it reads nothing here.

use super::super::admission::mentions_word;
use super::super::module_constants::{visit_exprs_in_statements, visit_statements, walk_expr};
use super::super::owner_method_result::with_owner_body;
use super::super::raising_calls::ExpectedRaises;
use super::super::related_tests::PythonRelatedCandidate;
use super::super::{PythonOwner, PythonTest, expr_full_name};
use super::CallRow;
use super::discarded_call::weak_read::is_inert;
use crate::domain::OracleKind;
use rustpython_parser::ast::{Constant, Expr, Operator, Ranged, Stmt, StmtRaise};

/// What names, sums and orderings may still raise on the other side.
const UNLIKE_VALUES: [&str; 3] = ["TypeError", "NameError", "UnboundLocalError"];

/// Whether the call is the whole body of a check for the error that exactly one
/// side of the changed condition raises.
pub(super) fn is_checked(
    row: &CallRow,
    owner: &PythonOwner,
    owner_source: Option<&str>,
    line_text: &str,
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> bool {
    let Some(source) = owner_source else {
        return false;
    };
    ExpectedRaises::read(owner, related_candidates).is_some_and(|raises| raises.contains(row))
        && related_candidates
            .iter()
            .map(|candidate| candidate.test)
            .find(|test| {
                test.file == row.file
                    && (test.line..test.line + test.body_text.lines().count()).contains(&row.line)
            })
            .is_some_and(|test| {
                let reads_message = checks_the_message(test, row.line);
                let names = |class: &str| mentions_word(&test.body_text, class);
                let catch_all = names("Exception") || names("BaseException");
                raised_on_one_side(owner, source, line_text, reads_message).is_some_and(|raised| {
                    if reads_message {
                        catch_all || names(&raised)
                    } else {
                        names(&raised)
                            && !catch_all
                            && !UNLIKE_VALUES.iter().any(|class| names(class))
                    }
                })
            })
}

/// Whether the error check around the line reads the message too. When several
/// checks share a line, each must.
fn checks_the_message(test: &PythonTest, line: usize) -> bool {
    let checks = || {
        test.assertions.iter().filter(|assertion| {
            assertion.line <= line
                && matches!(
                    assertion.oracle_kind,
                    OracleKind::ExactErrorVariant | OracleKind::BroadError
                )
        })
    };
    let last = checks().map(|assertion| assertion.line).max();
    last.is_some()
        && checks()
            .filter(|assertion| Some(assertion.line) == last)
            .all(|assertion| assertion.oracle_kind == OracleKind::ExactErrorVariant)
}

/// The class one side of the changed `if` always raises while the other side
/// holds no `raise`. A check that does not read the message also needs the other
/// side to hold nothing else that can raise.
fn raised_on_one_side(
    owner: &PythonOwner,
    source: &str,
    line_text: &str,
    reads_message: bool,
) -> Option<String> {
    with_owner_body(source, owner, |body| {
        let mut changed = body.iter().enumerate().filter_map(|(at, stmt)| {
            let Stmt::If(branch) = stmt else {
                return None;
            };
            let header = source.get(usize::from(branch.range().start())..)?;
            (header.lines().next()?.trim() == line_text.trim()).then_some((at, branch))
        });
        let (Some((at, branch)), None) = (changed.next(), changed.next()) else {
            return None;
        };
        let below = &body[at + 1..];
        let quiet = |parts: &[&[Stmt]]| {
            parts.iter().all(|part| {
                if reads_message {
                    holds_no_raise(part)
                } else {
                    part.iter().all(cannot_raise)
                }
            })
        };
        if let Some(raised) = always_raises(&branch.body) {
            return quiet(&[&branch.orelse, below]).then_some(raised);
        }
        if !branch.orelse.is_empty() {
            let raised = always_raises(&branch.orelse)?;
            return quiet(&[&branch.body, below]).then_some(raised);
        }
        let raised = always_raises(below)?;
        (matches!(branch.body.last(), Some(Stmt::Return(_))) && quiet(&[&branch.body]))
            .then_some(raised)
    })
    .flatten()
}

/// The class of the `raise` that ends the block, when nothing returns first.
fn always_raises(block: &[Stmt]) -> Option<String> {
    let Some(Stmt::Raise(StmtRaise {
        exc: Some(raised), ..
    })) = block.last()
    else {
        return None;
    };
    let mut returns = false;
    visit_statements(block, &mut |stmt| {
        returns |= matches!(stmt, Stmt::Return(_));
    });
    let class = match raised.as_ref() {
        Expr::Call(call) => call.func.as_ref(),
        other => other,
    };
    let name = expr_full_name(class)?;
    let last = name.rsplit('.').next().unwrap_or(&name).to_string();
    (!returns).then_some(last)
}

/// Whether the block's own text raises nothing with a message: it holds no
/// `raise` or `assert`, and calls only builtins, by position and on no written
/// text (`int("too big")` quotes it).
fn holds_no_raise(block: &[Stmt]) -> bool {
    const QUOTING_NO_MESSAGE: [&str; 12] = [
        "abs", "bool", "float", "int", "len", "list", "repr", "round", "sorted", "str", "sum",
        "tuple",
    ];
    let mut raises = false;
    visit_statements(block, &mut |stmt| {
        raises |= matches!(stmt, Stmt::Raise(_) | Stmt::Assert(_));
    });
    visit_exprs_in_statements(block, &mut |expr| {
        if let Expr::Call(call) = expr {
            let builtin = matches!(call.func.as_ref(), Expr::Name(name)
                if QUOTING_NO_MESSAGE.contains(&name.id.as_str())
                    // Of one empty argument these raise a message of their own.
                    || matches!(name.id.as_str(), "max" | "min")
                        && call.args.len() > 1
                        && !call.args.iter().any(|item| matches!(item, Expr::Starred(_))));
            let mut quotes = !call.keywords.is_empty();
            for argument in &call.args {
                walk_expr(argument, &mut |part| {
                    quotes |= matches!(part, Expr::JoinedStr(_))
                        || matches!(part, Expr::Constant(constant)
                            if matches!(constant.value, Constant::Str(_) | Constant::Bytes(_)));
                });
            }
            raises |= !builtin || quotes;
        }
    });
    !raises
}

/// A `return`, a plain assignment to a name, `pass`, or an `if` of these, whose
/// values are names, literals and sums, differences and products of them.
fn cannot_raise(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::Pass(_) => true,
        Stmt::Return(returned) => returned.value.as_deref().is_none_or(is_plain),
        Stmt::Assign(assign) => {
            let to_name = |target: &Expr| matches!(target, Expr::Name(_));
            assign.targets.iter().all(to_name) && is_plain(&assign.value)
        }
        Stmt::AugAssign(assign) => {
            matches!(assign.target.as_ref(), Expr::Name(_))
                && is_arithmetic(assign.op)
                && is_plain(&assign.value)
        }
        Stmt::If(branch) => {
            is_plain(&branch.test) && branch.body.iter().chain(&branch.orelse).all(cannot_raise)
        }
        _ => false,
    }
}

fn is_plain(value: &Expr) -> bool {
    match value {
        Expr::BinOp(operation) => {
            is_arithmetic(operation.op) && is_plain(&operation.left) && is_plain(&operation.right)
        }
        value => is_inert(value),
    }
}

fn is_arithmetic(operator: Operator) -> bool {
    matches!(operator, Operator::Add | Operator::Sub | Operator::Mult)
}
