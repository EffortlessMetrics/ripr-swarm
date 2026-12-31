use super::laid_out;

#[test]
fn a_braced_if_on_one_line_is_laid_out_over_several() {
    for (line, expected) in [
        (
            "  if (n >= 50) { return n - 5; }",
            &["if (n >= 50) {", " return n - 5; ", "}"][..],
        ),
        (
            "if (f(n) > (a + b)) {return 1} // } else {",
            &["if (f(n) > (a + b)) {", "return 1", "}"],
        ),
        (
            "if (a) { return { b: 1 }; }",
            &["if (a) {", " return { b: 1 }; ", "}"],
        ),
        (
            "if (a) { return 1; } else { return 2; }",
            &["if (a) {", " return 1; ", "} else {", " return 2; ", "}"],
        ),
        (
            "if (a) { return 1; } return 2;",
            &["if (a) {", " return 1; ", "}", " return 2;"],
        ),
        (
            "if (a) { return 1; } else return 2;",
            &["if (a) {", " return 1; ", "} else return 2;"],
        ),
        (
            "if (a === ')') { return '}'; }",
            &["if (a === ')') {", " return '}'; ", "}"],
        ),
    ] {
        assert_eq!(laid_out(line).as_deref(), Some(expected), "{line}");
    }
}

#[test]
fn any_other_line_is_left_as_it_is() {
    for line in [
        "if (n >= 50) {",
        "if (n >= 50) return n - 5;",
        "if (n >= 50",
        "if (n >= 50) { return n",
        "} else if (a) { return 1; }",
        "ifSet(a) { return 1; }",
        "return a ? 1 : 2;",
        "",
    ] {
        assert_eq!(laid_out(line), None, "{line}");
    }
}
