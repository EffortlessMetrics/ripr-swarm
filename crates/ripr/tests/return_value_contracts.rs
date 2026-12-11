//! Public API controls for return-value pins and their refusal boundaries (#12914).
//!
//! Each suite retains its assertions, feature availability and fixture lifetime.

mod return_value_contracts {
    mod awaited_matches_pin;
    mod bitwise_or_return_pin;
    mod concat_literal_return;
    mod constant_tail_cfg_twin;
    mod constant_tail_propagation;
    mod early_return_scalar_literal_credit;
    mod guard_return_closed_pin;
    mod helper_computed_expected_owner_pin;
    mod inventory;
    mod let_bound_lone_equality_pin;
    mod lossy_post_operation_pin;
    mod returned_comparison_boundary;
    mod unary_tail_return_pin;
}
