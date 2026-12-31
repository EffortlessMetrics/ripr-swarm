mod arguments;
mod bool_local;
pub(crate) use bool_local::{BoolLocals, with_bool_local_inlined};
pub(crate) use classify::OracleClassification;
mod bool_operands;
mod classify;
mod pattern_admission;
mod patterns;
mod placeholder_scope;
pub(crate) use placeholder_scope::PlaceholderScope;
mod reach;
mod scan;

pub(crate) use arguments::{
    assertion_compared_operands, assertion_compares_only_literals, assertion_oracle_text,
    complete_macro_arguments, equality_assertion_arguments, outer_assertion_condition,
};
pub(in crate::analysis) use arguments::{
    delimited_contents_at, delimited_range, split_top_level_commas,
};
#[cfg(test)]
pub(crate) use classify::classify_err_return_guard_twin;
pub(crate) use classify::{
    assertion_reads_placeholder, classify_assertion, classify_assertion_with,
    is_inequality_assertion, without_unfilled_expected, without_unfilled_expected_parts,
};
pub(crate) use pattern_admission::LazyDecls;
#[cfg(test)]
pub(crate) use pattern_admission::table_builds;
#[cfg(test)]
pub(crate) use patterns::contains_macro_invocation;
pub(crate) use patterns::{
    OracleTextShape, boolean_assertion_with_concrete_equality, has_oracle_text_shape,
    is_bound_result_error_assertion, is_exact_membership_any_assertion,
    is_inline_unwrap_err_error_assertion, is_unwrap_err_bound_error_assertion,
};
pub(crate) use reach::{lines_touching_unreached, retain_reached_oracles};
pub(crate) use scan::{
    call_result_variables, placeholder_bound_variables, uncompared_unwrap_err,
    unwrap_err_bound_variables,
};
pub(crate) use scan::{
    err_return_guard_oracles, err_return_guard_twin, extract_assertions, extract_assertions_in,
    extract_line_scanned_oracles, guarded_result_match_scan_with_shadow_authority,
    terminal_err_return_guard_oracle,
};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod assert_concrete_equality_tests;

#[cfg(test)]
mod relational_tests;

#[cfg(test)]
mod wildcard_tests;

#[cfg(test)]
mod discarded_matches_tests;

#[cfg(test)]
mod reach_tests;
