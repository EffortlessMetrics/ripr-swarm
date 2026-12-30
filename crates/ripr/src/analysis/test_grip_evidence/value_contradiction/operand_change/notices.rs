//! #23021: the assertion that holds on the new version of a change and fails on
//! the old one.
//!
//! The versions are run as for the opposite question ([`super::agreement`]),
//! and nothing unread counts: the expected side has one value on both versions,
//! which is the one the owner's side has on one of them alone. The assertion is a statement of the
//! test itself that no earlier `return` or `?` can skip.

use super::agreement::{RelatedTests, calls_two_paths};
use super::{
    Operand, Reading, ast, baseline_text, compared_operands, names_a_cfg,
    parse_clean_source_file_memoized, parse_operand, single_occurrence,
};
use crate::analysis::facts::{OracleFact, TestFact as TestSummary};
use ra_ap_syntax::{AstNode, SyntaxKind, ast::HasModuleItem};

/// A test and the assertion in it that notices a change.
pub(in crate::analysis) struct Noticed {
    pub(in crate::analysis) test: String,
    pub(in crate::analysis) file: std::path::PathBuf,
    pub(in crate::analysis) line: usize,
    pub(in crate::analysis) assertion: String,
    /// Whether it holds with the owner as it is, and fails with the old one.
    pub(in crate::analysis) holds_now: bool,
}

/// The first assertion of the tests that `is_one` admits which holds on one
/// version of the owner and fails on the other.
pub(in crate::analysis) fn a_test_notices_the_change(
    change: Option<(&str, &str)>,
    related: &RelatedTests<'_>,
    is_one: impl Fn(&TestSummary, &OracleFact) -> bool,
) -> Option<Noticed> {
    let baseline = baseline_text(related.owner.body.as_str(), change, related.files.old_owner)?;
    let both = related.versions(&baseline)?;
    if related.a_test_renews_a_type() {
        return None;
    }
    let mut noticed = None;
    related.each_assertion(
        &baseline,
        Some(&both),
        |seen, reading, (test, assertion)| {
            let is_plain = assertion.text.trim_start().starts_with("assert_eq!")
                || asserts_a_truth(&assertion.text);
            if is_plain
                && seen.apart
                && is_one(test, assertion)
                && !test.attrs.iter().any(|attribute| {
                    ["should_panic", "ignore", "cfg"]
                        .iter()
                        .any(|name| attribute.contains(name))
                })
                && !calls_two_paths(&test.body, &related.owner.name)
                && let Some(holds_now) =
                    reading.and_then(|reading| reading.holds_on_one_version(&assertion.text))
            {
                noticed = Some(Noticed {
                    test: test.name.clone(),
                    file: test.file.clone(),
                    line: test.start_line,
                    assertion: assertion.text.clone(),
                    holds_now,
                });
            }
            noticed.is_none()
        },
    );
    noticed
}

/// Whether `assertion` is an `assert!` of a value that is not ordered against
/// another: `assert!(!is_open(3))`, not `assert!(price(3) > 5)`.
fn asserts_a_truth(assertion: &str) -> bool {
    assertion.trim_start().starts_with("assert!")
        && crate::analysis::extract::outer_assertion_condition(assertion)
            .and_then(|condition| parse_operand(&condition))
            .is_some_and(|condition| {
                !condition
                    .syntax()
                    .descendants()
                    .filter_map(ast::BinExpr::cast)
                    .any(|compared| {
                        matches!(
                            compared.op_kind(),
                            Some(ast::BinaryOp::CmpOp(ast::CmpOp::Ord { .. }))
                        )
                    })
            })
}

impl Reading<'_> {
    /// The version that `assertion` holds on when it fails on the other one:
    /// `true` for the owner as it is.
    fn holds_on_one_version(&self, assertion: &str) -> Option<bool> {
        if !self.always_runs() {
            return None;
        }
        let operands = compared_operands(assertion, self.test_body);
        let values = self.leaves(&operands).or_else(|| {
            operands
                .iter()
                .map(|operand| {
                    let compared = operand.binding.as_deref().unwrap_or(&operand.text);
                    self.on_both(&parse_operand(compared)?)
                })
                .collect()
        })?;
        let values = values
            .iter()
            .map(|(new, old)| Some((self.types().settled(new)?, self.types().settled(old)?)))
            .collect::<Option<Vec<_>>>()?;
        let (now, before) = match values.as_slice() {
            [left, right] if left.0.same(&left.1) || right.0.same(&right.1) => {
                (left.0.same(&right.0), left.1.same(&right.1))
            }
            [(Operand::Bool(now), Operand::Bool(before))] => (*now, *before),
            _ => return None,
        };
        (now != before).then_some(now)
    }

    /// Whether the assertion is a statement of the test's own body, and nothing
    /// before it can leave the test.
    fn always_runs(&self) -> bool {
        let Some(at) = single_occurrence(self.test_body, self.assertion) else {
            return false;
        };
        if names_a_cfg(self.test_body) {
            return false;
        }
        let Some(parse) = parse_clean_source_file_memoized(self.test_body) else {
            return false;
        };
        let tree = parse.tree();
        let Some(body) = tree
            .items()
            .find_map(|item| match item {
                ast::Item::Fn(test) => test.body(),
                _ => None,
            })
            .and_then(|body| body.stmt_list())
        else {
            return false;
        };
        let leaves = body
            .syntax()
            .descendants_with_tokens()
            .filter(|element| usize::from(element.text_range().start()) < at)
            .any(|element| {
                matches!(
                    element.kind(),
                    SyntaxKind::RETURN_KW | SyntaxKind::QUESTION | SyntaxKind::LOOP_KW
                )
            });
        !leaves
            && body
                .syntax()
                .children()
                .any(|statement| usize::from(statement.text_range().start()) == at)
    }
}
