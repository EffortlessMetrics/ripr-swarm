mod constructor;
mod delimiter;
mod error_variant;
mod variants;
mod wildcard;

pub(in crate::analysis) use constructor::{
    error_constructor_call_paths, error_constructor_payloads, error_result_payload_literal_sets,
    error_result_payload_numeric_literals, numeric_err_literal_parseable,
    numeric_err_literals_differ, numeric_err_literals_equal, rust_string_literals,
};
pub(in crate::analysis) use delimiter::delimited_contents_at;
pub(in crate::analysis) use error_variant::{
    assertion_ignores_error_variant_payload, changed_error_variant,
    changed_error_variant_ok_or_fragment, compared_value_text, enclosing_err_construction,
    exact_error_variant, one_line_call_text, question_mark_error_variant, spells_result_err,
    standalone_error_variant_construction, text_in_ok_or_statement_context,
    unboxed_error_expression, variant_carries_payload,
};
pub(in crate::analysis) use variants::{
    enum_variant_values, path_value_is_constant, plain_enum_variant_path,
};
pub(super) use wildcard::is_rust_whitespace;
pub(in crate::analysis) use wildcard::is_wildcard_discard_binding;
