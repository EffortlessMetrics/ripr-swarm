mod calls;
mod groups;
mod literals;
pub(super) mod mask;
mod oracles;
pub(crate) mod property_macros;
mod returns;
mod shadow;
mod test_case_arrow;
mod text;

pub(in crate::analysis) use calls::path_value_map::{
    IteratorChain, integer_element, parse_iterator_chain,
};
pub(crate) use calls::stringify_ranges;
pub(crate) use calls::{
    MAX_CALL_FACTS_PER_LINE, attribute_ranges, call_name_bounds_before_paren, extract_call_facts,
    has_saturated_line, is_passed_by_name, line_at_call_budget, local_fn_pointer_call,
    method_runs_argument, offsets_inside_macro_invocation_delimiters, runs_its_arguments,
    turbofish_len,
};
pub(crate) use groups::{delimiters_balance, group_end};
pub(crate) use literals::{extract_literal_facts, extract_literals};
// `string_literal_spans` offsets index the unmasked text: a literal's
// contents are `text[open + 1..close]`, escapes unprocessed (#7133).
pub(crate) use mask::{
    line_comment_starts, mask_closed_fragment, mask_comments_and_strings, mask_with_char_literals,
    mask_with_string_delimiter_quotes, rust_identity_spans, string_literal_spans,
};
pub(crate) use oracles::{
    BoolLocals, LazyDecls, OracleClassification, OracleTextShape, PlaceholderScope,
    assertion_compared_operands, assertion_compares_only_literals, assertion_oracle_text,
    assertion_reads_placeholder, boolean_assertion_with_concrete_equality, call_result_variables,
    classify_assertion, classify_assertion_with, complete_macro_arguments,
    equality_assertion_arguments, err_return_guard_oracles, err_return_guard_twin,
    extract_assertions, extract_assertions_in, extract_line_scanned_oracles,
    guarded_result_match_scan_with_shadow_authority, has_oracle_text_shape,
    is_bound_result_error_assertion, is_exact_membership_any_assertion, is_inequality_assertion,
    is_inline_unwrap_err_error_assertion, is_unwrap_err_bound_error_assertion,
    lines_touching_unreached, outer_assertion_condition, placeholder_bound_variables,
    retain_reached_oracles, terminal_err_return_guard_oracle, uncompared_unwrap_err,
    unwrap_err_bound_variables, with_bool_local_inlined, without_unfilled_expected,
    without_unfilled_expected_parts,
};
#[cfg(test)]
pub(crate) use oracles::{classify_err_return_guard_twin, contains_macro_invocation, table_builds};
pub(in crate::analysis) use oracles::{
    delimited_contents_at, delimited_range, split_top_level_commas,
};
pub(crate) use returns::extract_return_facts;
pub(crate) use shadow::{
    ShadowAuthority, direct_call_start_offset_in_body, extract_pattern_words,
    fact_body_defines_callee_fn, fact_body_let_shadow_line, test_binds_an_asserted_or_every_call,
    test_binds_every_call, test_body_defines_callee_fn, test_body_let_shadow_line,
};
pub(crate) use test_case_arrow::{arrow_row_is_read, arrow_row_oracles, arrow_row_oracles_for_fn};
pub(crate) use text::extract_identifier_tokens;
