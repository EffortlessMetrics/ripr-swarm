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
use crate::domain::{OracleKind, OracleStrength};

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

#[cfg(test)]
mod tests;
