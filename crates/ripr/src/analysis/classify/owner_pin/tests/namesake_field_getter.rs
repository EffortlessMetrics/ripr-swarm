//! #22217: free-helper call typing and namesake getter negative controls.

use super::*;
use crate::analysis::classify::owner_pin::namesake_field_getter::{
    let_binds_whole_owner_call, namesake_expected_is_independent_local,
};
use crate::analysis::extract::test_body_defines_callee_fn;
use crate::analysis::facts::FunctionContainer;
use crate::analysis::rust_index::RustIndex;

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

fn matching_paren(masked: &str, open_at: usize) -> Option<usize> {
    let mut depth = 0i32;
    for (at, byte) in masked.as_bytes().iter().enumerate().skip(open_at) {
        match byte {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}

/// Production used to resolve these call shapes in `binding_type`; kept here as
/// contract tests for shadowing and nested-factory typing (#22217).
fn crate_free_fn_call_return_type(
    test: &TestSummary,
    initializer: &str,
    index: &RustIndex,
) -> Option<String> {
    let initializer = initializer.trim();
    let open = initializer.find('(')?;
    let callee = initializer[..open].trim();
    if !is_plain_identifier(callee) {
        return None;
    }
    if receiver_let_bindings(test, callee).is_some_and(|bindings| !bindings.is_empty()) {
        return None;
    }
    let masked = mask_comments_and_strings(initializer);
    let close = matching_paren(&masked, open)?;
    if !initializer[close + 1..].trim().is_empty() {
        return None;
    }
    let candidates: Vec<_> = index
        .functions()
        .iter()
        .filter(|function| function.name == callee)
        .collect();
    let free: Vec<_> = candidates
        .iter()
        .filter(|function| matches!(function.item.container, FunctionContainer::Free))
        .copied()
        .collect();
    let function = free_fn_call_target(&free)?;
    declared_return_type(function.body.as_ref())
}

fn free_fn_call_target<'a>(
    candidates: &[&'a crate::analysis::facts::FunctionFact],
) -> Option<&'a crate::analysis::facts::FunctionFact> {
    let first = *candidates.first()?;
    let return_type = declared_return_type(first.body.as_ref())?;
    for function in candidates.iter().skip(1) {
        if declared_return_type(function.body.as_ref())? != return_type {
            return None;
        }
    }
    Some(first)
}

fn test_local_call_return_type(test: &TestSummary, initializer: &str) -> Option<String> {
    let initializer = initializer.trim();
    let open = initializer.find('(')?;
    let callee = initializer[..open].trim();
    if !is_plain_identifier(callee) || !test_body_defines_callee_fn(&test.body, callee) {
        return None;
    }
    let masked = mask_comments_and_strings(&test.body);
    let mut search = 0usize;
    while let Some(offset) = masked[search..].find("fn ") {
        let start = search + offset;
        let name_start = start + 3;
        let name = masked[name_start..].trim_start();
        if let Some(after) = name.strip_prefix(callee)
            && after
                .chars()
                .next()
                .is_none_or(|ch| !(ch.is_ascii_alphanumeric() || ch == '_'))
        {
            let params_open = masked[start..].find('(')? + start;
            let params_close = matching_paren(&masked, params_open)?;
            let body_open = masked[params_close..].find('{')? + params_close;
            let slice_end = body_open.min(test.body.len().saturating_sub(1));
            return declared_return_type(&test.body[start..=slice_end]);
        }
        search = start + 3;
    }
    None
}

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
