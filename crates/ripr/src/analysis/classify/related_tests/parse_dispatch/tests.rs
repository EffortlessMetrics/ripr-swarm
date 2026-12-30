#![cfg(not(ripr_lib_test_skip = "analysis::classify::related_tests"))]
use super::{
    ParseFree, macro_operands, operand_expression, owner_module_path, parse_sites,
    receiver_value_is_known, spells_from_str_of, std_macros_only, turbofish_names_only,
};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::{SharedFactSlice, TestSummary};
use crate::analysis::rust_index::RustIndex;
use std::path::{Path, PathBuf};

fn sites(body: &str) -> usize {
    parse_sites(body, &mask_comments_and_strings(body), "Version").len()
}

#[test]
fn a_string_literal_parsed_into_the_type_is_a_site() {
    assert_eq!(sites("let v = \"1\".parse::<Version>();"), 1);
    assert_eq!(sites("let v = \"1\" . parse :: < Version > ( );"), 1);
    assert_eq!(sites("let v = r#\"1\"#.parse::<Version>();"), 1);
}

#[test]
fn other_receivers_and_targets_are_not_sites() {
    // Outside a function ripr cannot type an identifier.
    assert_eq!(sites("let v = text.parse::<Version>();"), 0);
    assert_eq!(sites("let v = \"1\".parse::<Other>();"), 0);
    assert_eq!(sites("let v = \"1\".parse::<Version<u8>>();"), 0);
    assert_eq!(sites("let v: Version = \"1\".parse().unwrap();"), 0);
    assert_eq!(sites("let v = \"1\".parse_with::<Version>();"), 0);
    assert_eq!(sites("// \"1\".parse::<Version>()"), 0);
    assert_eq!(sites("let s = \"\\\"1\\\".parse::<Version>()\";"), 0);
    assert_eq!(sites("let v = '\"'.parse::<Version>();"), 0);
    assert_eq!(sites("let v = b\"1\".parse::<Version>();"), 0);
    assert_eq!(sites("let v = br\"1\".parse::<Version>();"), 0);
    assert_eq!(sites("let v = br#\"1\"#.parse::<Version>();"), 0);
    assert_eq!(sites("let v = c\"1\".parse::<Version>();"), 0);
}

#[test]
fn the_turbofish_must_name_only_the_type() {
    assert!(turbofish_names_only("::<Version>()", "Version"));
    assert!(!turbofish_names_only("::<Version>(x)", "Version"));
    assert!(!turbofish_names_only("::<VersionReq>()", "Version"));
    assert!(!turbofish_names_only("()", "Version"));
}

#[test]
fn an_identifier_bound_once_to_a_str_is_a_site() {
    for body in [
        "fn t(text: &str) { text.parse::<Version>(); }",
        "fn t(text: &'static str) { text.parse::<Version>(); }",
        "fn t() { let text = \"1\"; text.parse::<Version>(); }",
        "fn t() { let text: &str = input(); text.parse::<Version>(); }",
    ] {
        assert_eq!(sites(body), 1, "{body}");
    }
}

#[test]
fn an_identifier_that_may_not_be_a_str_is_not_a_site() {
    for body in [
        "fn t(text: String) { text.parse::<Version>(); }",
        "fn t(text: &String) { text.parse::<Version>(); }",
        "fn t(text: &mut str) { text.parse::<Version>(); }",
        "fn t(text: &Raw) { text.parse::<Version>(); }",
        "fn t() { let text = make(); text.parse::<Version>(); }",
        "fn t(text: &str) { let text = Raw; text.parse::<Version>(); }",
        "fn t(value: &Raw) { value.text.parse::<Version>(); }",
        "fn t() { { let text = \"1\"; } text.parse::<Version>(); }",
        "fn t(rows: &[Raw]) { rows.iter().map(|text: &Raw| text.parse::<Version>()); }",
    ] {
        assert_eq!(sites(body), 0, "{body}");
    }
}

#[test]
fn from_str_is_spelled_for_the_whole_type_name_only() {
    let crates = std::collections::BTreeSet::from(["app".to_string()]);
    let module = ["units".to_string()];
    for text in [
        "Size::from_str(\"1\")",
        "Size :: from_str (\"1\")",
        "r#Size::from_str(\"1\")",
        "app::Size::from_str(\"1\")",
        "crate::units::Size::from_str(\"1\")",
        "super::Size::from_str(\"1\")",
        "super::super::units::Size::from_str(\"1\")",
        "<Size>::from_str(\"1\")",
        "<Size as FromStr>::from_str(\"1\")",
        "<app::Size as std::str::FromStr>::from_str(\"1\")",
        "< Size  as  ::core::str::FromStr >:: from_str(\"1\")",
        "Ok::<_, ()>(Size::from_str(\"1\"))",
    ] {
        assert!(spells_from_str_of(text, "Size", &module, &crates), "{text}");
    }
    for text in [
        "BigSize::from_str(\"1\")",
        "SizeBig::from_str(\"1\")",
        "Size::Big::from_str(\"1\")",
        "other::Size::from_str(\"1\")",
        "super::other::Size::from_str(\"1\")",
        "app::other::Size::from_str(\"1\")",
        "<BigSize as FromStr>::from_str(\"1\")",
        "<Size as Parse>::from_str(\"1\")",
        "<Vec<Size> as FromStr>::from_str(\"1\")",
        "<Big as Has>::Size::from_str(\"1\")",
        "Size::from_string(\"1\")",
        "load(\"Size::from_str\")",
    ] {
        assert!(
            !spells_from_str_of(text, "Size", &module, &crates),
            "{text}"
        );
    }
}

fn body_of(name: &str, start_line: usize, body: &str) -> TestSummary {
    TestSummary {
        name: name.to_string(),
        file: PathBuf::from("tests/sizes.rs"),
        start_line,
        end_line: start_line + body.lines().count(),
        body: body.into(),
        calls: SharedFactSlice::empty(),
        assertions: Vec::new(),
        literals: SharedFactSlice::empty(),
        attrs: SharedFactSlice::empty(),
        nested_fn_names: SharedFactSlice::empty(),
        let_bindings: SharedFactSlice::empty(),
        generated: None,
    }
}

#[test]
fn a_closure_parameter_is_never_a_known_receiver() {
    let test = body_of("t", 20, "fn t() { check(\"7\"); }");
    let own = body_of("check", 1, "fn check(s: &str) { s.parse::<Version>(); }");
    let closure = body_of(
        "check",
        1,
        "fn check(a: &str) { let f = |s: &str| s.parse::<Version>(); }",
    );
    assert!(receiver_value_is_known(&test, &own, "s"));
    assert!(!receiver_value_is_known(&test, &closure, "s"));
}

#[test]
fn the_owner_module_path_follows_the_file_under_src() {
    for (file, module) in [
        ("src/lib.rs", ""),
        ("src/main.rs", ""),
        ("src/units.rs", "units"),
        ("crates/a/src/x/units/mod.rs", "x::units"),
        ("tests/sizes.rs", ""),
    ] {
        assert_eq!(
            owner_module_path(Path::new(file)).join("::"),
            module,
            "{file}"
        );
    }
}

/// Whether `operand`, read in the test `body` or in the helper `check` that the
/// test calls, is shown to be parse-free.
fn parse_free(helper: Option<&str>, body: &str, operand: &str) -> bool {
    let index = RustIndex::default();
    let test = body_of("t", 20, body);
    let scope = helper.map_or_else(|| test.clone(), |helper| body_of("check", 1, helper));
    let Some(expression) = operand_expression(operand) else {
        return false;
    };
    ParseFree::of(&index, &test, &scope).is_some_and(|free| free.holds(&expression, 0))
}

#[test]
fn constructed_values_are_parse_free() {
    for operand in [
        "14",
        "(14)",
        "{ 14 }",
        "14 as u64",
        "-14",
        "7 * 2",
        "Size(14)",
        "Size::new(14)",
        "app::Version::new(1, 2, 3)",
        "u64::from(14u8)",
        "Vec::<u8>::new()",
        "Ok::<Size, String>(Size(14))",
        "Some::<u64>(14)",
        "Err::<Size, String>(String::from(\"bad\"))",
        "7u64.saturating_mul(2)",
        "14u32.into()",
        "\"x\".to_string()",
        "Size(14).clone()",
        "format!(\"{}\", 14)",
        "format!(\"{{x}} {0:>4}\", 14)",
        "vec![14, 15]",
        "[14][0]",
        "(14, 1).0",
        "u64::MAX",
    ] {
        assert!(parse_free(None, "fn t() {}", operand), "{operand}");
    }
}

#[test]
fn values_not_proven_parse_free_are_refused() {
    for operand in [
        "make()",
        "app::make()",
        "Size::from_str(\"7\")",
        "str::parse::<Size>(\"7\")",
        "FromStr::from_str(\"7\")",
        "<Size as Make>::make()",
        "\"7\".parse::<Size>()",
        "Some(\"7\").map(app::make)",
        "Some(\"7\").and_then(str::parse::<Size>)",
        "app::statics::seven",
        "&mut Size(0)",
        "Box::leak(Box::new(Size(0)))",
        "Cell::new(Size(0))",
        "AtomicU64::new(0)",
        "{ let a = 14; a }",
        "unsafe { 14 }",
        "[14][index]",
        "vec![14; count]",
        "format!(\"{want}\")",
        "format!(\"{:width$}\", 14)",
        "format!(\"{}\", make())",
        "mine!(14)",
        "|| 14",
        "unbound",
    ] {
        assert!(!parse_free(None, "fn t() {}", operand), "{operand}");
    }
}

#[test]
fn bindings_are_parse_free_only_from_parse_free_sources() {
    for body in [
        "fn t() { let want = 14; }",
        "fn t() { let (want, b) = (14, 1); }",
        "fn t() { let ((want, _), b) = ((14, 0), 1); }",
        "fn t() { for want in [14, 15] {} }",
        "fn t() { for want in &[14] {} }",
    ] {
        assert!(parse_free(None, body, "want"), "{body}");
    }
    for body in [
        "fn t() { let mut want = 14; }",
        "fn t() { let want = 0; let want = 14; }",
        "fn t() { let want = &mut Size(0); }",
        "fn t() { let want: &mut Size = slot(); }",
        "fn t() { let want = Some(&mut 0); }",
        "fn t() { let (want, b) = make(); }",
        "fn t() { for want in rows() {} }",
        "fn t() { for want in [make()] {} }",
        "fn t() { for want in &mut [14] {} }",
        "fn t() { match 14 { want => {} } }",
    ] {
        assert!(!parse_free(None, body, "want"), "{body}");
    }
}

#[test]
fn helper_parameters_need_every_route_to_be_a_read_call() {
    let helper = "fn check(want: u64) {}";
    let rebinding = "fn check(want: u64) { let want = Size(want); }";
    for (helper, body) in [
        (helper, "fn t() { check(14); }"),
        (helper, "fn t() { for w in [14] { check(w); } }"),
        (rebinding, "fn t() { check(14); }"),
    ] {
        assert!(parse_free(Some(helper), body, "want"), "{helper} {body}");
    }
    for (helper, body) in [
        (helper, "fn t() { check(make()); }"),
        (helper, "fn t() { check(14); let f = check; f(make()); }"),
        (helper, "fn t() { check(14); (check)(make()); }"),
        (helper, "fn t() { check(14); run(check); }"),
        ("fn check(want: &mut Size) {}", "fn t() { check(14); }"),
        (rebinding, "fn t() { check(make()); }"),
        (
            "fn check(want: u64) { let want = make(want); }",
            "fn t() { check(14); }",
        ),
        (
            "fn check(want: u64) { let want = want; let want = 1; }",
            "fn t() { check(14); }",
        ),
    ] {
        assert!(!parse_free(Some(helper), body, "want"), "{helper} {body}");
    }
}

fn test_scope(body: &str) -> TestSummary {
    body_of("t", 1, body)
}

#[test]
fn std_macros_only_accepts_bare_and_std_or_core_roots() {
    for body in [
        "#[test]\nfn t() { assert_eq!(1, 1); }",
        "#[test]\nfn t() { std::assert_eq!(1, 1); }",
        "#[test]\nfn t() { ::std::assert_eq!(1, 1); }",
        "#[test]\nfn t() { core::assert_eq!(1, 1); }",
        "#[test]\nfn t() { ::core :: assert_ne ! (1, 2); }",
        "#[test]\nfn t() { debug_assert!(true); ::std::debug_assert_eq!(1, 1); }",
    ] {
        assert!(std_macros_only(&[test_scope(body)], None), "{body}");
    }
}

#[test]
fn std_macros_only_reads_shadowing_from_the_whole_integration_file() {
    let test_body =
        "#[test]\nfn t() {\n    core::assert_eq!(\"75\".parse::<Size>(), Ok(Size(150)));\n}\n";
    let file = format!(
        "use app::Size;\nmod core {{ pub use ::std::stringify as assert_eq; }}\n{test_body}"
    );
    assert!(!std_macros_only(&[body_of("t", 1, test_body)], Some(&file)));
}

#[test]
fn std_macros_only_refuses_other_namespaced_macros_and_imports() {
    for body in [
        "#[test]\nfn t() { my_mod::assert_eq!(1, 1); }",
        "#[test]\nfn t() { other::std::assert_eq!(1, 1); }",
        "#[test]\nfn t() { ::other::assert_eq!(1, 1); }",
        "#[test]\nfn t() { self::assert_eq!(1, 1); }",
        "#[test]\nfn t() { super::assert_eq!(1, 1); }",
        "#[test]\nfn t() { crate::assert_eq!(1, 1); }",
        "use other::assert_eq;\n#[test]\nfn t() { assert_eq!(1, 1); }",
        "#[test]\nfn t() { my_assert_eq!(1, 1); }",
    ] {
        assert!(!std_macros_only(&[test_scope(body)], None), "{body}");
    }
}

#[test]
fn macro_operands_reads_std_qualified_assertion_names() {
    let operands = macro_operands("::std::assert_eq!(a.parse::<T>(), b);");
    assert_eq!(
        operands.map(|(name, _)| name),
        Some("::std::assert_eq".to_string())
    );
    let spaced = macro_operands(":: std :: assert_eq ! (parsed, want);");
    assert_eq!(
        spaced.map(|(name, ops)| (name, ops.len())),
        Some(("::std::assert_eq".to_string(), 2))
    );
}

#[test]
fn a_comma_inside_a_turbofish_does_not_split_an_operand() {
    let operands = |text: &str| macro_operands(text).map(|(_, operands)| operands);
    assert_eq!(
        operands("assert_eq!(a, Ok::<Size, Vec<u8>>(b), \"why\")"),
        Some(vec![
            "a".to_string(),
            "Ok::<Size, Vec<u8>>(b)".to_string(),
            "\"why\"".to_string(),
        ])
    );
    assert_eq!(
        operands("assert!(a < b, c > d)"),
        Some(vec!["a < b".to_string(), "c > d".to_string()])
    );
}
