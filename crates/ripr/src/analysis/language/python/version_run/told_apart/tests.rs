#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Which edits leave the conditions of a line alone.

use super::keeps_the_conditions;

#[test]
fn only_an_edit_beside_the_conditions_is_read() {
    for (new, old) in [
        (
            "return 3 if len(s) > 3 else 2",
            "return 1 if len(s) > 3 else 2",
        ),
        (
            "    r = 3 if a and b else 2  # new",
            "    r = 1 if a and  b else 2",
        ),
        (
            "7 if n < 0 else 3 if n > 3 else 2",
            "7 if n < 0 else 1 if n > 3 else 2",
        ),
    ] {
        assert!(keeps_the_conditions(new, old), "{new}");
    }
    for (new, old) in [
        ("return 1 if n > 4 else 2", "return 1 if n > 3 else 2"),
        ("return 1 if s else 2 if t else 3", "return 1 if s else 2"),
        ("return n > 4", "return n > 3"),
        ("if n > 3:", "if n > 3:"),
    ] {
        assert!(!keeps_the_conditions(new, old), "{new}");
    }
}
