#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classifier"))]
use super::*;

fn owner_line(source: &str, name: &str) -> Option<usize> {
    let root = parsed(source)?;
    let function = unique_free_function(root.syntax(), name)?;
    sole_error_source_line(source, &function)
}

fn test_observes(source: &str, test: &str, owner: &str) -> bool {
    parsed(source).is_some_and(|root| {
        unique_function(root.syntax(), test)
            .is_some_and(|function| asserts_owner_err(&function, owner))
    })
}

#[test]
fn ok_compared_with_none_observes_the_flip() {
    // RIPR-SPEC-0227 decision 5: `.ok() == None` is `is_err()`, written
    // directly, through a constant-row table row or a check helper.
    let direct = "#[test]\nfn t() {\n    assert_eq!(port(\"http\").ok(), None);\n}\n";
    assert!(test_observes(direct, "t", "port"));
    let swapped = "#[test]\nfn t() {\n    assert_eq!(None, port(\"http\").ok(), \"words\");\n}\n";
    assert!(test_observes(swapped, "t", "port"));
    let table = "#[test]\nfn t() {\n    let cases = [(\"50%\", Some(50)), (\"lots\", None)];\n    for (text, want) in cases {\n        assert_eq!(port(text).ok(), want, \"{text}\");\n    }\n}\n";
    assert!(test_observes(table, "t", "port"));
    let helper = "fn check(text: &str, want: Option<u16>) {\n    assert_eq!(port(text).ok(), want, \"{text}\");\n}\n#[test]\nfn t() {\n    check(\"80\", Some(80));\n    check(\"http\", None);\n}\n";
    assert!(test_observes(helper, "t", "port"));
    let unrelated_parameter = "fn display(port: u16) -> u16 {\n    port\n}\n#[test]\nfn t() {\n    assert_eq!(port(\"http\").ok(), None);\n}\n";
    assert!(test_observes(unrelated_parameter, "t", "port"));
}

#[test]
fn ok_compared_with_some_or_unrun_does_not_observe_the_flip() {
    for (label, source) in [
        (
            "a Some expectation",
            "#[test]\nfn t() {\n    assert_eq!(port(\"80\").ok(), Some(80));\n}\n",
        ),
        (
            "assert_ne",
            "#[test]\nfn t() {\n    assert_ne!(port(\"80\").ok(), None);\n}\n",
        ),
        (
            "no None row",
            "#[test]\nfn t() {\n    let cases = [(\"50\", Some(50)), (\"7\", Some(7))];\n    for (text, want) in cases {\n        assert_eq!(port(text).ok(), want);\n    }\n}\n",
        ),
        (
            "a computed table",
            "#[test]\nfn t() {\n    let cases = rows();\n    for (text, want) in cases {\n        assert_eq!(port(text).ok(), want);\n    }\n}\n",
        ),
        (
            "a row that may be skipped",
            "#[test]\nfn t() {\n    let cases = [(\"lots\", None)];\n    for (text, want) in cases {\n        if text.is_empty() { continue; }\n        assert_eq!(port(text).ok(), want);\n    }\n}\n",
        ),
        (
            "a conditional assertion in the loop",
            "#[test]\nfn t() {\n    let cases = [(\"lots\", None)];\n    for (text, want) in cases {\n        if text.len() > 9 {\n            assert_eq!(port(text).ok(), want);\n        }\n    }\n}\n",
        ),
        (
            "a helper called with Some only",
            "fn check(text: &str, want: Option<u16>) {\n    assert_eq!(port(text).ok(), want);\n}\n#[test]\nfn t() {\n    check(\"80\", Some(80));\n}\n",
        ),
        (
            "a helper that rebinds its parameter",
            "fn check(text: &str, want: Option<u16>) {\n    let want = Some(1);\n    assert_eq!(port(text).ok(), want);\n}\n#[test]\nfn t() {\n    check(\"http\", None);\n}\n",
        ),
        (
            "a helper that may return first",
            "fn check(text: &str, want: Option<u16>) {\n    if text.is_empty() { return; }\n    assert_eq!(port(text).ok(), want);\n}\n#[test]\nfn t() {\n    check(\"http\", None);\n}\n",
        ),
        (
            "a helper asserting another function",
            "fn check(text: &str, want: Option<u16>) {\n    assert_eq!(other(text).ok(), want);\n}\n#[test]\nfn t() {\n    check(\"http\", None);\n}\n",
        ),
        (
            "a helper call inside a closure",
            "fn check(text: &str, want: Option<u16>) {\n    assert_eq!(port(text).ok(), want);\n}\n#[test]\nfn t() {\n    let f = || check(\"http\", None);\n}\n",
        ),
        (
            "a shadowing const None",
            "const None: Option<u16> = Some(3);\n#[test]\nfn t() {\n    assert_eq!(port(\"80\").ok(), None);\n}\n",
        ),
        (
            "an imported None in a table",
            "use other::None;\n#[test]\nfn t() {\n    let cases = [(\"lots\", None)];\n    for (text, want) in cases {\n        assert_eq!(port(text).ok(), want);\n    }\n}\n",
        ),
        (
            "a None variant passed to a helper",
            "enum E { None }\nfn check(text: &str, want: Option<u16>) {\n    assert_eq!(port(text).ok(), want);\n}\n#[test]\nfn t() {\n    check(\"http\", None);\n}\n",
        ),
        (
            "a helper name that resolves to an import",
            "use other::check;\nmod dead {\n    fn check(text: &str, want: Option<u16>) {\n        assert_eq!(port(text).ok(), want);\n    }\n}\n#[test]\nfn t() {\n    check(\"http\", None);\n}\n",
        ),
        (
            "a helper name renamed onto a struct",
            "struct Check(&'static str, Option<u16>);\nuse Check as check;\nmod dead {\n    pub fn check(text: &str, want: Option<u16>) {\n        assert_eq!(port(text).ok(), want);\n    }\n}\n#[test]\nfn t() {\n    check(\"http\", None);\n}\n",
        ),
        (
            "a helper called with a non-None constant",
            "fn check(text: &str, want: Option<u16>) {\n    assert_eq!(port(text).ok(), want);\n}\n#[test]\nfn t() {\n    check(\"80\", WANT);\n}\n",
        ),
        (
            "None filling a parameter the helper does not compare",
            "fn check(text: &str, want: Option<u16>, note: Option<u16>) {\n    assert_eq!(port(text).ok(), want);\n}\n#[test]\nfn t() {\n    check(\"80\", WANT, None);\n}\n",
        ),
        (
            "a test-local binding of the helper's name",
            "fn check(text: &str, want: Option<u16>) {\n    assert_eq!(port(text).ok(), want);\n}\nfn skip(_: &str, _: Option<u16>) {}\n#[test]\nfn t() {\n    let check = skip;\n    check(\"http\", None);\n}\n",
        ),
        (
            "a helper-local const rebinding the owner",
            "fn check(text: &str, want: Option<u16>) {\n    const port: fn(&str) -> Result<u16, ()> = other;\n    assert_eq!(port(text).ok(), want);\n}\n#[test]\nfn t() {\n    check(\"http\", None);\n}\n",
        ),
        (
            "a test-local const rebinding the owner",
            "#[test]\nfn t() {\n    const port: fn(&str) -> Result<u16, ()> = other;\n    assert_eq!(port(\"80\").ok(), None);\n}\n",
        ),
        (
            "a test-local import renamed onto the owner",
            "#[test]\nfn t() {\n    use crate::other as port;\n    assert_eq!(port(\"80\").ok(), None);\n}\n",
        ),
        (
            "a bare None pattern in the file (fail closed)",
            "fn kind(v: Option<u16>) -> u8 {\n    match v {\n        None => 0,\n        Some(_) => 1,\n    }\n}\n#[test]\nfn t() {\n    assert_eq!(port(\"http\").ok(), None);\n}\n",
        ),
        (
            "a helper-local const hiding the compared parameter",
            "fn check(text: &str, want: Option<u16>) {\n    const want: Option<u16> = Some(3);\n    assert_eq!(port(text).ok(), want);\n}\n#[test]\nfn t() {\n    check(\"http\", None);\n}\n",
        ),
        (
            "a helper parameter named like the owner",
            "fn check(text: &str, want: Option<u16>, port: fn(&str) -> Result<u16, ()>) {\n    assert_eq!(port(text).ok(), want);\n}\n#[test]\nfn t() {\n    check(\"http\", None, fake);\n}\n",
        ),
        (
            "a cfg-gated helper assertion",
            "fn check(text: &str, want: Option<u16>) {\n    #[cfg(any())]\n    assert_eq!(port(text).ok(), want);\n}\n#[test]\nfn t() {\n    check(\"http\", None);\n}\n",
        ),
        (
            "an import hiding the row binding in the loop",
            "#[test]\nfn t() {\n    let cases = [(\"12\", None), (\"3\", Some(7))];\n    for (text, want) in cases {\n        use consts::want;\n        assert_eq!(port(text).ok(), want);\n    }\n}\n",
        ),
        (
            "a None column bound by a different loop",
            "#[test]\nfn t() {\n    let cases = [(\"12\", None)];\n    for (text, want) in cases {\n        let _ = (text, want);\n    }\n    for _row in [1] {\n        assert_eq!(port(\"12\").ok(), want);\n    }\n}\n",
        ),
        (
            "a file-level const rebinding the owner",
            "const port: fn(&str) -> Result<u16, ()> = fake;\n#[test]\nfn t() {\n    assert_eq!(port(\"80\").ok(), None);\n}\n",
        ),
        (
            "a file-level struct named like the owner",
            "struct port<'a>(&'a str);\n#[test]\nfn t() {\n    assert_eq!(port(\"80\").ok(), None);\n}\n",
        ),
        (
            "a helper whose assertion operand returns",
            "fn check(text: &str, want: Option<u16>) {\n    assert!({ return; true });\n    assert_eq!(port(text).ok(), want);\n}\n#[test]\nfn t() {\n    check(\"http\", None);\n}\n",
        ),
        (
            "a test whose assertion operand returns",
            "#[test]\nfn t() {\n    assert!({ return; true });\n    assert_eq!(port(\"http\").ok(), None);\n}\n",
        ),
        (
            "a helper that may leave through ?",
            "fn check(text: &str, want: Option<u16>) -> Option<()> {\n    text.chars().next()?;\n    assert_eq!(port(text).ok(), want);\n    Some(())\n}\n#[test]\nfn t() {\n    check(\"\", None);\n}\n",
        ),
    ] {
        assert!(
            !test_observes(source, "t", "port"),
            "{label} must not observe the flip"
        );
    }
}

#[test]
fn a_lone_passthrough_question_mark_is_the_sole_error_source() {
    let source = "pub fn port(text: &str) -> Result<u16, std::num::ParseIntError> {\n    let port: u16 = text.trim().parse()?;\n    Ok(port)\n}\n";
    assert_eq!(owner_line(source, "port"), Some(2));
    let looped = "pub fn total(s: &str) -> Result<u32, E> {\n    let mut sum = 0;\n    for c in s.chars() {\n        let d = (digit(c))?;\n        sum += d;\n    }\n    Ok(sum)\n}\n";
    assert_eq!(owner_line(looped, "total"), Some(4));
}

#[test]
fn any_other_error_source_refuses_the_flip() {
    for (label, source) in [
        (
            "second ?",
            "pub fn total(s: &str) -> Result<u32, E> {\n    no_letters(s)?;\n    let d = digit(s)?;\n    Ok(d)\n}\n",
        ),
        (
            "early return",
            "pub fn total(s: &str) -> Result<u32, E> {\n    if s.is_empty() { return Ok(0); }\n    let d = digit(s)?;\n    Ok(d)\n}\n",
        ),
        (
            "Err tail",
            "pub fn total(s: &str) -> Result<u32, E> {\n    let d = digit(s)?;\n    if d > 9 { Err(E::Bad) } else { Ok(d) }\n}\n",
        ),
        (
            "error-shaping operand",
            "pub fn total(s: &str) -> Result<u32, E> {\n    let d = digit(s).map_err(|_| E::Bad)?;\n    Ok(d)\n}\n",
        ),
        (
            "variant operand",
            "pub fn total(s: &str) -> Result<u32, E> {\n    let d = s.parse::<u32>().ok().ok_or(E::Bad)?;\n    Ok(d)\n}\n",
        ),
        (
            "macro body",
            "pub fn total(s: &str) -> Result<u32, E> {\n    let d = digit(s)?;\n    check!(d);\n    Ok(d)\n}\n",
        ),
        (
            "lowercase error mapper",
            "pub fn total(s: &str) -> Result<u32, E> {\n    let d = digit(s).map_err(convert)?;\n    Ok(d)\n}\n",
        ),
        (
            "lowercase ok_or argument",
            "pub fn total(s: &str) -> Result<u32, E> {\n    let d = s.parse::<u32>().ok().ok_or(err)?;\n    Ok(d)\n}\n",
        ),
        (
            "type-path callee",
            "pub fn total(s: &str) -> Result<u32, E> {\n    let d = E::parse(s)?;\n    Ok(d)\n}\n",
        ),
        (
            "non-Ok tail",
            "pub fn total(s: &str) -> Result<u32, E> {\n    let d = digit(s)?;\n    validate(d)\n}\n",
        ),
        (
            "closure",
            "pub fn total(s: &str) -> Result<u32, E> {\n    let f = || digit(s);\n    let d = f()?;\n    Ok(d)\n}\n",
        ),
    ] {
        assert_eq!(owner_line(source, "total"), None, "{label}");
    }
}

#[test]
fn methods_and_non_result_owners_are_out_of_scope() {
    let method = "impl P { pub fn port(text: &str) -> Result<u16, E> {\n    let p = text.parse()?;\n    Ok(p)\n} }\n";
    assert_eq!(owner_line(method, "port"), None);
    let option = "pub fn port(text: &str) -> Option<u16> {\n    let p = text.parse().ok()?;\n    Some(p)\n}\n";
    assert_eq!(owner_line(option, "port"), None);
}

#[test]
fn err_side_assertions_observe_the_flip() {
    for body in [
        "assert!(port(\"http\").is_err());",
        "assert!(port(\"http\").is_err(), \"words are refused\");",
        "assert!(!port(\"http\").is_ok());",
        "assert!(matches!(port(\"http\"), Err(_)));",
        "port(\"http\").unwrap_err();",
        "port(\"http\").expect_err(\"refused\");",
        // Rule 3's shared gate reads a tail assertion too.
        "assert!(port(\"http\").is_err())",
    ] {
        let source = format!(
            "#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn refuses() {{\n        assert_eq!(port(\"8\"), Ok(8));\n        {body}\n    }}\n}}\n"
        );
        assert!(test_observes(&source, "refuses", "port"), "{body}");
    }
}

#[test]
fn ok_side_or_unexecuted_assertions_do_not_observe_the_flip() {
    for (label, source) in [
        (
            "is_ok",
            "#[test]\nfn t() {\n    assert!(port(\"8\").is_ok());\n}\n",
        ),
        (
            "inside if",
            "#[test]\nfn t() {\n    if false { assert!(port(\"x\").is_err()); }\n}\n",
        ),
        (
            "should_panic",
            "#[test]\n#[should_panic]\nfn t() {\n    assert!(port(\"x\").is_err());\n}\n",
        ),
        (
            "shadowed owner",
            "#[test]\nfn t() {\n    let port = |_: &str| Err::<u16, ()>(());\n    assert!(port(\"x\").is_err());\n}\n",
        ),
        (
            "owner rebound",
            "#[test]\nfn t() {\n    let port = other_port;\n    assert!(port(\"x\").is_err());\n}\n",
        ),
        (
            "cfg on the statement",
            "#[test]\nfn t() {\n    #[cfg(any())]\n    assert!(port(\"x\").is_err());\n}\n",
        ),
        (
            "cfg on the tail",
            "#[test]\nfn t() {\n    #[cfg(any())]\n    assert!(port(\"x\").is_err())\n}\n",
        ),
        (
            "an attribute elsewhere in the body",
            "#[test]\nfn t() {\n    assert!(port(\"x\").is_err());\n    #[allow(unused)]\n    let _n = 1;\n}\n",
        ),
        (
            "a leaving ? in an assertion message",
            "#[test]\nfn t() {\n    assert!(port(\"x\").is_err(), \"{}\", f()?);\n}\n",
        ),
        (
            "a block in an assertion message",
            "#[test]\nfn t() {\n    assert!(port(\"x\").is_err(), \"{}\", { 0 });\n}\n",
        ),
        (
            "skip macro",
            "#[test]\nfn t() {\n    skip_if_offline!();\n    assert!(port(\"x\").is_err());\n}\n",
        ),
        (
            "early return",
            "#[test]\nfn t() {\n    return;\n    assert!(port(\"x\").is_err());\n}\n",
        ),
        (
            "wrapper call",
            "#[test]\nfn t() {\n    assert!(wrap(port(\"x\")).is_err());\n}\n",
        ),
        (
            "cfg-gated module",
            "#[cfg(any())]\nmod m {\n    #[test]\n    fn t() {\n        assert!(port(\"x\").is_err());\n    }\n}\n",
        ),
        (
            "Ok pattern",
            "#[test]\nfn t() {\n    assert!(matches!(port(\"x\"), Ok(_)));\n}\n",
        ),
        (
            "macro inside the asserted call",
            "#[test]\nfn t() {\n    assert!(port({ skip!(); \"x\" }).is_err());\n}\n",
        ),
        (
            "return inside the matches scrutinee",
            "#[test]\nfn t() {\n    assert!(matches!(port(if true { return } else { \"x\" }), Err(_)));\n}\n",
        ),
    ] {
        assert!(!test_observes(source, "t", "port"), "{label}");
    }
}

#[test]
fn a_respelled_statement_compares_equal_and_a_changed_one_does_not() {
    let same = canonical_try_statement("let port = text.trim().parse::<u16>()?;");
    assert_eq!(
        same.as_deref(),
        Some("let port: u16 = text.trim().parse()?;")
    );
    assert_eq!(
        canonical_try_statement("let port: u16 = text.trim().parse()?;"),
        same
    );
    assert_eq!(
        canonical_try_statement("let d = (digit(c))?;"),
        canonical_try_statement("let d = digit(c)?;")
    );
    for changed in [
        "let port: u16 = text.parse()?;",
        "let port: u16 = text.trim().parse_strict()?;",
        "let port: u16 = text.trim().parse().and_then(check)?;",
        "let port = text.trim().parse::<u8>()?;",
        "let port: u8 = text.trim().parse()?;",
        "let port: u16 = (text.trim().parse)()?;",
    ] {
        assert_ne!(canonical_try_statement(changed), same, "{changed}");
    }
    assert_ne!(
        canonical_try_statement("push_u8(s.parse()?);"),
        canonical_try_statement("push_u16(s.parse()?);")
    );
    assert_ne!(
        canonical_try_statement("let d = (cfg.parse)(s)?;"),
        canonical_try_statement("let d = cfg.parse(s)?;")
    );
    assert_eq!(
        canonical_try_statement("let d = digit(c).unwrap_or(0);"),
        None
    );
    assert_eq!(canonical_try_statement("let d = a(c)? + b(c)?;"), None);
    // Parentheses around a looser operand carry precedence.
    assert_ne!(
        canonical_try_statement("let d = (a + b)?;"),
        canonical_try_statement("let d = a + b?;")
    );
    // An attribute on the `let` is not a respelling.
    assert_eq!(
        canonical_try_statement("#[cfg(feature = \"x\")] let p: u16 = s.parse()?;"),
        None
    );
}

#[test]
fn macro_definitions_and_inner_cfg_make_a_test_file_unreadable() {
    let plain = "#![cfg(test)]\nuse super::*;\nuse std::fmt;\n#[test]\nfn t() { assert!(port(\"x\").is_err()); }\n";
    let root = parsed(plain).map(|root| root.syntax().clone());
    assert!(root.is_some_and(|root| test_file_macros_and_inner_cfg_are_plain(&root)));
    for source in [
        "macro_rules! assert { ($($t:tt)*) => {}; }\n#[test]\nfn t() { assert!(port(\"x\").is_err()); }\n",
        "mod tests {\n    #![cfg(any())]\n    #[test]\n    fn t() { assert!(port(\"x\").is_err()); }\n}\n",
        "#![cfg(any())]\n#[test]\nfn t() { assert!(port(\"x\").is_err()); }\n",
        "use helpers::assert;\n#[test]\nfn t() { assert!(port(\"x\").is_err()); }\n",
        "use helpers::noop as assert;\n#[test]\nfn t() { assert!(port(\"x\").is_err()); }\n",
        "use helpers::assert_eq;\n#[test]\nfn t() { assert!(port(\"x\").is_err()); }\n",
        "use helpers::*;\n#[test]\nfn t() { assert!(port(\"x\").is_err()); }\n",
        "#[macro_use]\nmod helpers;\n#[test]\nfn t() { assert!(port(\"x\").is_err()); }\n",
    ] {
        let root = parsed(source).map(|root| root.syntax().clone());
        assert!(
            root.is_some_and(|root| !test_file_macros_and_inner_cfg_are_plain(&root)),
            "{source}"
        );
    }
}
