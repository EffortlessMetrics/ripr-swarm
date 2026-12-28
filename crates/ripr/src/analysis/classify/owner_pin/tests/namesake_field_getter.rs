//! #22217: free-helper call typing and namesake getter negative controls.

use super::{index, receiver_let_bindings};
use crate::analysis::classify::owner_pin::namesake_field_getter::{
    crate_free_fn_call_return_type, let_binds_whole_owner_call,
    namesake_expected_is_independent_local, test_local_call_return_type,
};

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

#[test]
fn crate_free_fn_call_return_type_reads_make_v() {
    let index = index(&[("src/lib.rs", LIB), ("tests/field.rs", TEST_SRC)]);
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "reads_the_field")
        .expect("indexed test");
    assert_eq!(
        crate_free_fn_call_return_type(test, "make_v()", &index).as_deref(),
        Some("Item")
    );
}

#[test]
fn let_binds_whole_owner_call_refuses_mut_rebound() {
    let test_src = "
#[test]
fn reads_the_field() {
    let v = make_v();
    let mut size = v.size();
    size = 2;
    assert_eq!(size, 2);
}";
    let index = index(&[("src/lib.rs", LIB), ("tests/field.rs", test_src)]);
    let test = index
        .tests()
        .iter()
        .find(|t| t.name == "reads_the_field")
        .unwrap();
    assert!(let_binds_whole_owner_call(test, "size", "size").is_none());
}

#[test]
fn namesake_expected_is_independent_local_refuses_expression_literal() {
    let test_src = "
#[test]
fn reads_the_field() {
    let v = make_v();
    let size = 0 + v.size();
    assert_eq!(v.size(), size);
}";
    let index = index(&[("src/lib.rs", LIB), ("tests/field.rs", test_src)]);
    let test = index
        .tests()
        .iter()
        .find(|t| t.name == "reads_the_field")
        .unwrap();
    assert!(!namesake_expected_is_independent_local(
        test, "size", "size"
    ));
}

#[test]
fn crate_free_fn_call_return_type_refuses_shadowed_helper() {
    let test_src = "
#[test]
fn reads_the_field() {
    let make_v = || Item { size: 2, cap: 5, name: String::new() };
    let v = make_v();
    assert_eq!(v.size(), 2);
}";
    let index = index(&[("src/lib.rs", LIB), ("tests/field.rs", test_src)]);
    let test = index
        .tests()
        .iter()
        .find(|t| t.name == "reads_the_field")
        .unwrap();
    assert!(crate_free_fn_call_return_type(test, "make_v()", &index).is_none());
}

#[test]
fn test_local_call_return_type_reads_nested_factory() {
    let test_src = "
#[test]
fn reads_the_field() {
    fn make_v() -> Item { Item { size: 2, cap: 5, name: String::new() } }
    let v = make_v();
    assert_eq!(v.size(), 2);
}";
    let index = index(&[("src/lib.rs", LIB), ("tests/field.rs", test_src)]);
    let test = index
        .tests()
        .iter()
        .find(|t| t.name == "reads_the_field")
        .unwrap();
    assert_eq!(
        test_local_call_return_type(test, "make_v()").as_deref(),
        Some("Item")
    );
    assert!(
        receiver_let_bindings(test, "v").is_some(),
        "nested factory fn must not block receiver let bindings"
    );
}
