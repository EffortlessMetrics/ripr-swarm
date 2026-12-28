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
use super::super::module_constants::{visit_exprs_in_statements, visit_statements};
use super::super::owner_method_result::with_owner_body;
use super::super::raising_calls::ExpectedRaises;
use super::super::related_tests::PythonRelatedCandidate;
use super::super::{PythonOwner, PythonTest, expr_full_name};
use super::CallRow;
use crate::domain::OracleKind;
use rustpython_parser::ast::{Expr, Ranged, Stmt, StmtRaise};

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
                raised_on_one_side(owner, source, line_text, checks_the_message(test, row.line))
                    .is_some_and(|raised| {
                        [raised.as_str(), "Exception", "BaseException"]
                            .iter()
                            .any(|class| mentions_word(&test.body_text, class))
                    })
            })
}

/// Whether the error check around the line reads the message too.
fn checks_the_message(test: &PythonTest, line: usize) -> bool {
    test.assertions
        .iter()
        .filter(|assertion| {
            assertion.line <= line
                && matches!(
                    assertion.oracle_kind,
                    OracleKind::ExactErrorVariant | OracleKind::BroadError
                )
        })
        .max_by_key(|assertion| assertion.line)
        .is_some_and(|assertion| assertion.oracle_kind == OracleKind::ExactErrorVariant)
}

/// The class one side of the changed `if` always raises while the other side
/// raises nothing. The other side may still call something that raises, which
/// matters unless the check reads the message.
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
        let quiet =
            |parts: &[&[Stmt]]| parts.iter().all(|part| raises_nothing(part, reads_message));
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

fn raises_nothing(block: &[Stmt], calls_are_fine: bool) -> bool {
    let mut raises = false;
    visit_statements(block, &mut |stmt| {
        raises |= matches!(stmt, Stmt::Raise(_) | Stmt::Assert(_));
    });
    if !calls_are_fine {
        visit_exprs_in_statements(block, &mut |expr| {
            raises |= matches!(expr, Expr::Call(_) | Expr::Subscript(_));
        });
    }
    !raises
}
