#![cfg(not(ripr_lib_test_skip = "analysis::classify::related_tests"))]
use super::{formats_without_options, option_line_flags};

const WIDTH_ELSE: &str = "fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    if formatter.width().is_none() {
        write!(formatter, \"{}\", self.major)
    } else {
        let len = digits(self.major)
            + self.pre.len();
        pad(formatter, len, self.major)
    }
}";

fn flagged(body: &str) -> Vec<usize> {
    option_line_flags(body)
        .iter()
        .enumerate()
        .filter_map(|(at, flag)| flag.then_some(at))
        .collect()
}

#[test]
fn the_else_block_of_a_width_is_none_guard_needs_a_width() {
    assert_eq!(flagged(WIDTH_ELSE), vec![4, 5, 6]);
}

#[test]
fn then_blocks_of_set_option_guards_need_the_option() {
    for guard in [
        "f.width().is_some()",
        "f.precision().is_some()",
        "let Some(w) = f.width()",
        "f.alternate()",
        "f.sign_plus()",
        "f.sign_aware_zero_pad()",
    ] {
        let body = format!(
            "fn fmt(&self, f: &mut Formatter) -> fmt::Result {{\n    if {guard} {{\n        pad(f)?;\n    }}\n    write!(f, \"x\")\n}}"
        );
        assert_eq!(flagged(&body), vec![2], "{guard}");
    }
    let negated = "fn fmt(&self, f: &mut Formatter) -> fmt::Result {\n    if !f.alternate() {\n        a(f)\n    } else {\n        b(f)\n    }\n}";
    assert_eq!(flagged(negated), vec![4]);
}

#[test]
fn other_guards_and_shapes_are_not_read() {
    for body in [
        // Not the formatter parameter.
        "fn fmt(&self, f: &mut Formatter) -> fmt::Result {\n    if g.width().is_none() {\n        a(f)\n    } else {\n        b(f)\n    }\n}",
        // A combined guard.
        "fn fmt(&self, f: &mut Formatter) -> fmt::Result {\n    if f.width().is_some() && self.0 {\n        a(f)\n    }\n    b(f)\n}",
        // The branch that runs without options.
        "fn fmt(&self, f: &mut Formatter) -> fmt::Result {\n    if f.width().is_none() {\n        a(f)\n    }\n    b(f)\n}",
        // An `else if` chain.
        "fn fmt(&self, f: &mut Formatter) -> fmt::Result {\n    if f.width().is_none() {\n        a(f)\n    } else if c {\n        b(f)\n    }\n    Ok(())\n}",
        // No formatter parameter.
        "fn fmt(&self, f: &mut String) -> fmt::Result {\n    if f.width().is_some() {\n        a(f)\n    }\n    Ok(())\n}",
    ] {
        assert!(flagged(body).is_empty(), "{body}");
    }
}

#[test]
fn a_line_sharing_the_guard_or_the_closing_brace_is_not_flagged() {
    let body = "fn fmt(&self, f: &mut Formatter) -> fmt::Result {\n    if f.alternate() { a(f)?; }\n    b(f)\n}";
    assert!(flagged(body).is_empty());
}

#[test]
fn plain_placeholders_set_no_option() {
    for body in [
        "assert_eq!(\"123\", format!(\"{}\", v));",
        "assert_eq!(format!(\"{v} {0} {:?} {x:?}\", w), \"a\");",
        "let s = v.to_string(); assert_eq!(s, \"{{literal}}\");",
    ] {
        assert!(formats_without_options(body), "{body}");
    }
}

#[test]
fn any_format_spec_may_set_an_option() {
    for body in [
        "assert_eq!(format!(\"{:20}\", v), \"x\");",
        "assert_eq!(format!(\"{v:>8}\"), \"x\");",
        "assert_eq!(format!(\"{:#}\", v), \"x\");",
        "assert_eq!(format!(\"{:#?}\", v), \"x\");",
        "assert_eq!(format!(\"{:.3}\", v), \"x\");",
        "assert_eq!(format!(\"{:w$}\", v, w = 4), \"x\");",
        "assert_eq!(format!(\"{:+}\", v), \"x\");",
    ] {
        assert!(!formats_without_options(body), "{body}");
    }
}
