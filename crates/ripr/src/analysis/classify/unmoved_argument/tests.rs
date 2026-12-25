use super::{CleanedArgument, Cleaning, calls_itself, cleaned_parameter};

fn change(signature: &str, old: &str, new: &str) -> Option<(bool, usize, Cleaning)> {
    cleaned_parameter(&format!("{signature} {{\n    {new}\n}}"), old, new)
}

#[test]
fn one_cleaning_method_on_a_parameter_is_read() {
    let str_owner = "pub fn slug(n: u8, s: &str) -> String";
    for (signature, old, new, expected) in [
        (str_owner, "inner(s)", "inner(s.trim())", Cleaning::Trim),
        (
            str_owner,
            "inner(s.trim_end())",
            "inner(s)",
            Cleaning::TrimEnd,
        ),
        (
            str_owner,
            "inner(s)",
            "inner(&s.to_lowercase())",
            Cleaning::Lowercase,
        ),
        (
            "pub fn slug<S: AsRef<str>>(n: u8, s: S) -> String",
            "inner(s.as_ref())",
            "inner(s.as_ref().trim())",
            Cleaning::Trim,
        ),
        (
            "fn f(n: u8, d: i32) -> i32",
            "g(d)",
            "g(d.abs())",
            Cleaning::Abs,
        ),
    ] {
        assert_eq!(
            change(signature, old, new),
            Some((false, 1, expected)),
            "{old} to {new}"
        );
    }
    for (signature, old, new) in [
        // Something else changed too, or not a parameter.
        (str_owner, "inner(s)", "outer(s.trim())"),
        (str_owner, "inner(x.s)", "inner(x.s.trim())"),
        (str_owner, "inner(t)", "inner(t.trim())"),
        (
            str_owner,
            "let s = own(); inner(s)",
            "let s = own(); inner(s.trim())",
        ),
        // `trim` may be a workspace method of this type.
        ("fn f(n: u8, s: Wire) -> u8", "g(s)", "g(s.trim())"),
        // Changes a clean value too.
        (str_owner, "inner(s)", "inner(s.trim_matches('a'))"),
    ] {
        assert_eq!(change(signature, old, new), None, "{old} to {new}");
    }
}

#[test]
fn only_an_argument_the_method_gives_back_is_left_alone() {
    let cleaned = CleanedArgument {
        owner: "slug".to_string(),
        has_receiver: false,
        position: 0,
        cleaning: Cleaning::Trim,
    };
    let leaves = |statements: &str, assertion: &str| {
        let body = format!("fn t() {{\n    {statements}\n    {assertion};\n}}\n");
        cleaned.leaves_operands(&body, assertion).unwrap_or(false)
    };
    for (statements, assertion) in [
        ("", "assert_eq!(slug(\"a b\"), \"a-b\")"),
        ("", "assert_eq!(slug(\"a\").len(), 1)"),
        ("let r = slug(\"a b\");", "assert_eq!(r, \"a-b\")"),
        (
            "let i = \"a b\";",
            "assert_eq!(slug(i), String::from(\"a-b\"))",
        ),
        ("", "assert!(slug(\"a\") == \"a\", \"{}\", slug(\" a\"))"),
    ] {
        assert!(leaves(statements, assertion), "{statements} {assertion}");
    }
    for (statements, assertion) in [
        ("", "assert_eq!(slug(\" a\"), \"a\")"),
        ("", "assert_eq!(slug(\"a\"), slug(\" a\"))"),
        ("let r = slug(\" a\");", "assert_eq!(r, \"a\")"),
        ("let i = input();", "assert_eq!(slug(i), \"a\")"),
        ("for i in [\" a\"] {}", "assert_eq!(slug(i), \"a\")"),
        ("", "assert!(slug(\"a\") == wrap(\" a\"))"),
        ("", "assert_eq!(run(slug), \"a\")"),
        ("let w = wrap(\" a\");", "assert_eq!(slug(\"a\"), w)"),
        ("", "assert_eq!(other(\"a\"), \"a\")"),
        // A local bound to itself has no literal to read.
        ("let i = &i;", "assert_eq!(slug(i), \"a\")"),
        ("let i = (&i).to_string();", "assert_eq!(slug(&i), \"a\")"),
        ("let i = &j;\n    let j = &i;", "assert_eq!(slug(i), \"a\")"),
    ] {
        assert!(!leaves(statements, assertion), "{statements} {assertion}");
    }
}

#[test]
fn a_function_that_calls_itself_is_told_from_one_that_does_not() {
    for (body, expected) in [
        (
            "fn slug(s: &str) -> usize { if s == \"a\" { return slug(\" a\"); } s.len() }",
            true,
        ),
        ("fn slug(&self) -> usize { self.next.slug() }", true),
        ("fn slug(s: &str) -> usize { slugs(s) }", false),
        ("fn slug(s: &str) -> usize { s.len() } // slug(s)", false),
    ] {
        assert_eq!(calls_itself(body), expected, "{body}");
    }
}
