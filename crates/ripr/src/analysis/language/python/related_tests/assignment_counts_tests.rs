#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::{plain_assignment_counts, plain_assignment_lines};

/// One pass over the test answers for every name what one pass per name does.
#[test]
fn one_pass_counts_what_a_pass_per_name_counts() {
    let body = "got = f(1)\n    got = f(2)\ngot == 3\ngot += 1\ngotten = 4\nself.got = 5\ngot.x = 6\ngot: int = 7\ngot=8\nother =f(9)\nother\t= 10\ngröße = f(11)\ngröße= f(12)\n値 = 1\na = b = 2\na, b = 3\n = 4\ncall(got=5)\n  # got = 6\n\ngot";
    let counts = plain_assignment_counts(body);
    for name in [
        "got", "gotten", "other", "größe", "gr", "値", "a", "b", "self", "x", "call", "go",
    ] {
        assert_eq!(
            counts.get(name).copied().unwrap_or(0),
            plain_assignment_lines(body, name),
            "{name}"
        );
    }
    assert_eq!(counts.get("got"), Some(&3));
    assert_eq!(counts.get("other"), Some(&2));
    assert_eq!(counts.get("gr"), None);
}
