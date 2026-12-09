#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::python"))]
use super::{qualified_call_is_owner, trailing_name_start};

/// #14089: the scan stopped on a non-ASCII identifier char and the slice
/// began one byte later, inside it.
#[test]
fn a_non_ascii_receiver_or_module_chain_stays_whole() {
    let code = "assert größe.owner(1) == 2";
    let name_start = code.len() - "owner(1) == 2".len();
    assert_eq!(&code[name_start..name_start + 5], "owner");
    assert!(qualified_call_is_owner(
        code,
        name_start,
        "owner",
        &["größe.owner".to_string()]
    ));
    assert!(!qualified_call_is_owner(
        code,
        name_start,
        "owner",
        &["e.owner".to_string()]
    ));
    let before = "x = prüfer";
    assert_eq!(&before[trailing_name_start(before, false)..], "prüfer");
    let before = "x = a.grö";
    assert_eq!(&before[trailing_name_start(before, false)..], "grö");
    assert_eq!(&before[trailing_name_start(before, true)..], "a.grö");
    let before = "x = pkg.mod";
    assert_eq!(&before[trailing_name_start(before, false)..], "mod");
    assert_eq!(&before[trailing_name_start(before, true)..], "pkg.mod");
}
