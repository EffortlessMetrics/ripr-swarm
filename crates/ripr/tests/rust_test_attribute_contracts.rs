//! Rust test-provider attribute contracts at the public check API (#12914).
//!
//! Keep the original fixture helpers and assertions in separate modules.
//! These modules share the Rust owner-pin attribute admission and row-binding
//! owners. Each fixture retains its private scratch directory and counter.

#[path = "rust_test_attribute_contracts/inventory.rs"]
mod inventory;
#[path = "rust_test_attribute_contracts/rstest_named_case_rows.rs"]
mod rstest_named_case_rows;
#[path = "rust_test_attribute_contracts/test_case_arrow_expected_value.rs"]
mod test_case_arrow_expected_value;
#[path = "rust_test_attribute_contracts/test_case_row_boundary_inputs.rs"]
mod test_case_row_boundary_inputs;
#[path = "rust_test_attribute_contracts/test_log_test_attribute.rs"]
mod test_log_test_attribute;
#[path = "rust_test_attribute_contracts/traced_test_attribute.rs"]
mod traced_test_attribute;
