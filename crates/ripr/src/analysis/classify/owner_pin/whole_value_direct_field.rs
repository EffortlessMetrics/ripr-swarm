//! #22063: direct field literals beside an owner call (`assert_eq!(build(3).retries, 99)`)
//! use the same closed field evaluation as whole-record pins (#7894).

use super::helper_arguments;
use super::{ReturnPathGate, WholeValueField};
use crate::analysis::facts::{OracleFact, TestSummary};
use crate::analysis::rust_index::RustIndex;
use ra_ap_syntax::ast;

/// Literal expected value and owner-call text for a direct field comparison.
pub(super) fn paired_direct_field_literal(
    operands: [&str; 2],
    gate: &WholeValueField,
    owner: &str,
    test: &TestSummary,
    assertion: &OracleFact,
    index: &RustIndex,
) -> Option<(String, String)> {
    paired_direct_field_literal_for_field(operands, &gate.field, owner, test, assertion, index)
}

/// [`paired_direct_field_literal`] without a whole-value pin gate.
pub(in crate::analysis) fn paired_direct_field_literal_for_field(
    operands: [&str; 2],
    field: &str,
    owner: &str,
    test: &TestSummary,
    assertion: &OracleFact,
    index: &RustIndex,
) -> Option<(String, String)> {
    let suffix = format!(".{field}");
    [(0_usize, 1_usize), (1, 0)]
        .into_iter()
        .find_map(|(field_at, literal_at)| {
            let literal = helper_arguments::expected_literal(operands[literal_at], index)?;
            let call_text = owner_call_text_for_field_operand(
                operands[field_at],
                &suffix,
                owner,
                test,
                assertion,
            )?;
            Some((literal.to_string(), call_text))
        })
}

fn owner_call_text_for_field_operand(
    operand: &str,
    field_suffix: &str,
    owner: &str,
    test: &TestSummary,
    assertion: &OracleFact,
) -> Option<String> {
    let operand = operand.trim();
    let base = operand.strip_suffix(field_suffix)?.trim();
    if base.is_empty() {
        return None;
    }
    if let Some(init) = super::bound_owner_initializer(test, base, owner) {
        return Some(init.to_string());
    }
    if let Some(init) =
        super::let_bound_owner_call(test, assertion, base, field_suffix, owner, false, false)
    {
        return Some(init.to_string());
    }
    field_read_matches(operand, field_suffix.strip_prefix('.')?)?;
    Some(base.to_string())
}

fn field_read_matches(operand: &str, field: &str) -> Option<()> {
    let expr = crate::analysis::classify::owner_value_sink::parse_expression(operand)?;
    let ast::Expr::FieldExpr(read) = expr else {
        return None;
    };
    (read.name_ref()?.text() == field).then_some(())
}

impl WholeValueField {
    /// Text of the pinned field value when the comparison names the field
    /// directly with a literal expected operand (#22063).
    pub(super) fn pinned_direct_field_literal(
        &self,
        expected: &str,
        index: &RustIndex,
    ) -> Option<String> {
        helper_arguments::expected_literal(expected, index).map(|literal| literal.to_string())
    }
}

/// Whether this comparison is a direct field literal pin rather than a
/// whole-record literal pin.
pub(super) fn is_direct_field_literal_comparison(
    path: &ReturnPathGate,
    expected: &str,
    index: &RustIndex,
) -> bool {
    let ReturnPathGate::WholeValueField(gate) = path else {
        return false;
    };
    gate.pinned_direct_field_literal(expected, index).is_some()
}
