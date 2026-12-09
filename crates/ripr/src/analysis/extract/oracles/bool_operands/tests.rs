#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::extract"))]
use super::is_path_head;

#[test]
fn path_heads_reject_what_is_no_whole_path() -> Result<(), String> {
    for head in [
        "PartialEq::",
        "std::cmp::PartialEq::",
        "Result :: ",
        "<_ as PartialEq>::",
        "<Result<u8, E> as PartialEq>::",
        "C::<{ 2 }>::",
        "C::<{ A > B }>::",
    ] {
        if !is_path_head(head) {
            return Err(format!("{head}: must read as a path head"));
        }
    }
    // #8081: an unbalanced const block, a brace or `;` in the angles, a
    // space not beside a separator, and an operator before the path.
    for head in [
        "C::<{ 2 >::",
        "C::<2 }>::",
        "C::<A; B>::",
        "{ x }::",
        "x Result::",
        "flag && PartialEq::",
        "a < b::",
        "Result",
    ] {
        if is_path_head(head) {
            return Err(format!("{head}: must not read as a path head"));
        }
    }
    Ok(())
}
