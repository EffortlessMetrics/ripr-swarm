//! Public API controls for assertion admission and observation (#12914).
//!
//! Each suite retains its assertions, feature availability and fixture lifetime.

mod assertion_contracts {
    mod assertion_helper_credit;
    mod assertion_refusal_miss_split;
    mod block_on_async_block_assertions;
    mod check_helper_argument_pins;
    mod dead_context_assertion_admission;
    mod debug_assertion_limit;
    mod helper_oracle_confirmation;
    mod inline_const_assertion_probe_family;
    mod inventory;
    mod literal_only_assertion_credit;
    mod local_macro_assertion_expansion;
    mod match_arm_assert_admission;
    mod parser_assertion_provenance;
    mod partialeq_assert_dispatch;
    mod predicate_constant_assertion;
    mod predicate_record_field_masked;
    mod refused_assertion_beside_weak_oracle;
    mod rust_assertion_provider_macro_inventory;
    mod try_operand_in_test_assertion;
    mod unread_assertion_macro_row;
}
