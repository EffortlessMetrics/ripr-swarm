//! RIPR-SPEC-0197, "Lone-equality pins": `assert!(owner(..) == v)` fails
//! exactly when `assert_eq!(owner(..), v)` does.
//!
//! The extractor grades the first form as a relational check, whatever it
//! compares. For a changed condition that grade alone kept
//! `assert!(price(50) == 3)` weak beside a credited
//! `assert_eq!(price(50), 3)` (#21408).

use super::owner_pin::equality_condition_operands;
use crate::analysis::extract::classify_assertion;
use crate::analysis::facts::OracleFact;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use crate::domain::{OracleKind, OracleStrength};
use ra_ap_syntax::{AstNode, SyntaxNode, ast, ast::HasName};

/// `assertion` graded as its `assert_eq!` twin, when it is a plain
/// `assert!(left == right)`, or the terminal guard `if left != right { return
/// Err(..) }`, whose twin is a strong oracle. The text stays as the test
/// spells it. The caller checks that the macros and `Err` keep their meaning.
pub(in crate::analysis) fn graded_as_assert_eq(assertion: &OracleFact) -> Option<OracleFact> {
    if assertion.kind != OracleKind::RelationalCheck || assertion.strength != OracleStrength::Weak {
        return None;
    }
    let [left, right] = equality_condition_operands(&assertion.text)?;
    let twin = classify_assertion(&format!("assert_eq!({left}, {right});"));
    (twin.strength == OracleStrength::Strong).then(|| OracleFact {
        kind: twin.kind,
        strength: twin.strength,
        ..assertion.clone()
    })
}

/// Whether `assertion` names a local that `test_body` binds in more than one
/// block. In `{ let p = 1; assert!(p == 1); } let p = f(5);` the check is not
/// on the `p` that holds the call, and the related reading matches by name.
pub(in crate::analysis) fn names_a_local_of_two_blocks(
    assertion: &OracleFact,
    test_body: &str,
) -> bool {
    let Some(parse) = parse_clean_source_file_memoized(test_body) else {
        return true;
    };
    let tree = parse.tree();
    let words = assertion
        .text
        .split(|letter: char| !letter.is_alphanumeric() && letter != '_')
        .collect::<Vec<_>>();
    let scope = |name: &SyntaxNode| {
        name.ancestors()
            .find(|outer| {
                ast::StmtList::can_cast(outer.kind())
                    || ast::ClosureExpr::can_cast(outer.kind())
                    || ast::MatchArm::can_cast(outer.kind())
                    || ast::ForExpr::can_cast(outer.kind())
            })
            .map(|outer| outer.text_range())
    };
    let bound = tree
        .syntax()
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .filter_map(|pattern| {
            let name = pattern.name()?.text().to_string();
            words
                .contains(&name.as_str())
                .then(|| (name, scope(pattern.syntax())))
        })
        .collect::<Vec<_>>();
    bound.iter().enumerate().any(|(at, (name, own))| {
        bound
            .iter()
            .skip(at + 1)
            .any(|(other, scope)| other == name && scope != own)
    })
}

#[cfg(test)]
mod tests;
