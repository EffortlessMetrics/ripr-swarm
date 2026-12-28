//! #22217: free-helper call typing and namesake getter negative controls.

use super::{index, receiver_let_bindings};
use crate::analysis::classify::owner_pin::namesake_field_getter::{
    crate_free_fn_call_return_type, let_binds_whole_owner_call,
    namesake_expected_is_independent_local, test_local_call_return_type,
};
use crate::analysis::rust_index::{RustIndex, TestSummary};

const LIB: &str = "
pub struct Item { pub size: u64, pub cap: u64, pub name: String }
impl Item { pub fn size(&self) -> u64 { self.size } }
fn make_v() -> Item { Item { size: 2, cap: 5, name: String::new() } }
";

const TEST_SRC: &str = "
use field_read::*;

#[test]
fn reads_the_field() {
    let v = make_v();
    assert_eq!(v.size(), 2);
}
";

fn reads_the_field_test(index: &RustIndex) -> Result<&TestSummary, String> {
    index
        .tests()
        .iter()
        .find(|test| test.name == "reads_the_field")
        .ok_or_else(|| "missing indexed test reads_the_field".to_string())
}

#[test]
fn crate_free_fn_call_return_type_reads_make_v() -> Result<(), String> {
    let index = index(&[("src/lib.rs", LIB), ("tests/field.rs", TEST_SRC)]);
    let test = reads_the_field_test(&index)?;
    assert_eq!(
        crate_free_fn_call_return_type(test, "make_v()", &index).as_deref(),
        Some("Item")
    );
    Ok(())
}

#[test]
fn let_binds_whole_owner_call_refuses_mut_rebound() -> Result<(), String> {
    let test_src = "
#[test]
fn reads_the_field() {
    let v = make_v();
    let mut size = v.size();
    size = 2;
    assert_eq!(size, 2);
}";
    let index = index(&[("src/lib.rs", LIB), ("tests/field.rs", test_src)]);
    let test = reads_the_field_test(&index)?;
    assert!(let_binds_whole_owner_call(test, "size", "size").is_none());
    Ok(())
}

#[test]
fn namesake_expected_is_independent_local_refuses_expression_literal() -> Result<(), String> {
    let test_src = "
#[test]
fn reads_the_field() {
    let v = make_v();
    let size = 0 + v.size();
    assert_eq!(v.size(), size);
}";
    let index = index(&[("src/lib.rs", LIB), ("tests/field.rs", test_src)]);
    let test = reads_the_field_test(&index)?;
    assert!(!namesake_expected_is_independent_local(
        test, "size", "size"
    ));
    Ok(())
}

#[test]
fn crate_free_fn_call_return_type_refuses_shadowed_helper() -> Result<(), String> {
    let test_src = "
#[test]
fn reads_the_field() {
    let make_v = || Item { size: 2, cap: 5, name: String::new() };
    let v = make_v();
    assert_eq!(v.size(), 2);
}";
    let index = index(&[("src/lib.rs", LIB), ("tests/field.rs", test_src)]);
    let test = reads_the_field_test(&index)?;
    assert!(crate_free_fn_call_return_type(test, "make_v()", &index).is_none());
    Ok(())
}

#[test]
fn test_local_call_return_type_reads_nested_factory() -> Result<(), String> {
    let test_src = "
#[test]
fn reads_the_field() {
    fn make_v() -> Item { Item { size: 2, cap: 5, name: String::new() } }
    let v = make_v();
    assert_eq!(v.size(), 2);
}";
    let index = index(&[("src/lib.rs", LIB), ("tests/field.rs", test_src)]);
    let test = reads_the_field_test(&index)?;
    assert_eq!(
        test_local_call_return_type(test, "make_v()").as_deref(),
        Some("Item")
    );
    let bindings = receiver_let_bindings(test, "v")
        .ok_or_else(|| "nested factory fn must not block receiver let bindings".to_string())?;
    assert!(
        !bindings.is_empty(),
        "nested factory fn must not block receiver let bindings"
    );
    Ok(())
}
