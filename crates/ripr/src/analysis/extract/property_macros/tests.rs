#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::extract"))]
use super::*;

#[test]
fn ordinary_turbofish_calls_cancel_property_only_refusal() {
    for call in [
        "owner::<u32>(2)",
        "super::owner::<Vec<u32>>(2)",
        "owner::<for<'a> fn(&'a str)>(2)",
    ] {
        let body = format!("prop_assert_eq!(owner(1),1); assert_eq!({call},2);");
        assert!(!property_only_call_names(&body).contains("owner"), "{call}");
    }
    assert!(property_only_call_names("prop_assert_eq!(owner::<u32>(1),1);").contains("owner"));
    for outside in [
        "owner::<Vec<u32>>::new()",
        "owner::<u32>; other(2)",
        "owner::for<'a>(2)",
    ] {
        let body = format!("prop_assert_eq!(owner(1),1); {outside};");
        assert!(
            property_only_call_names(&body).contains("owner"),
            "{outside}"
        );
    }
}

#[test]
fn raw_scanner_view_excludes_opaque_oracles_without_changing_coordinates() {
    let body = "fn test() {\r\n proptest! { ensure!(owner(1) == 1, \"discarded 日本語 🦀\"); }\r\n ensure!(owner(2) == 2, \"real\");\r\n}";
    let safe = property_safe_scanner_text(body);
    assert_eq!(safe.len(), body.len());
    assert_eq!(safe.find("owner(2)"), body.find("owner(2)"));
    assert!(!safe.contains("owner(1)"));
    assert_eq!(
        safe.bytes().filter(|byte| *byte == b'\n').count(),
        body.bytes().filter(|byte| *byte == b'\n').count()
    );
    assert!(matches!(
        property_safe_scanner_text("owner(2)"),
        std::borrow::Cow::Borrowed(_)
    ));
}

#[test]
fn property_spans_respect_literals_comments_and_function_lookalikes() {
    let source = r####"// proptest! { fn phantom() {} }
/* quickcheck! { /* nested */ fn phantom() {} } */
let text = r###"prop_assert_eq!(owner(1), [)])"###;
let escaped = "proptest! { \" }";
let character = '}';
fn proptest(x: u32) -> u32 { x }
let value = prop_assert_eq(owner(2));
other::prop_assert_eq /* between */ ! /* open */ (owner([1, { 2 }]), r#") }"#);
owner(3);
"####;
    let macros = opaque_property_macros(source);
    assert_eq!(macros.len(), 1);
    assert_eq!(macros[0].name, "prop_assert_eq");
    assert!(source[macros[0].range.clone()].ends_with("r#\") }\"#)"));
    assert!(!property_only_call_names(source).contains("owner"));
    let mentions = mentioned_identifiers(&source[macros[0].range.clone()]);
    assert!(mentions.contains(&"owner".to_string()));
    assert!(!mentions.contains(&"phantom".to_string()));
}

#[test]
fn property_only_call_refusal_subtracts_independent_outside_calls() {
    assert!(property_only_call_names("prop_assert_eq!(owner(1), 1);").contains("owner"));
    assert!(
        !property_only_call_names("prop_assert_eq!(owner(1), 1); assert_eq!(owner(2), 2);")
            .contains("owner")
    );
    assert!(
        property_only_call_names(
            "prop_assert_eq!(owner(1), 1); // owner(2)\nlet s = \"owner(3)\";"
        )
        .contains("owner")
    );
    assert!(
        !property_only_call_names("fn prop_assert_eq(x: u32) {} prop_assert_eq(owner(1));")
            .contains("owner")
    );
}

#[test]
fn declarations_do_not_cancel_property_only_call_refusal() {
    for outside in [
        "fn owner() {}",
        "fn /* declaration */ owner() {}",
        "fn r#owner() {}",
        "struct owner(i32);",
        "struct r#owner(i32);",
        "type Callback = fn(i32);",
        "enum Choice { owner(i32), Other }",
        "let owner(value) = opaque;",
    ] {
        let body = format!("{outside} prop_assert_eq!(owner(100),90);");
        assert!(
            property_only_call_names(&body).contains("owner"),
            "{outside}"
        );
    }
    assert!(!property_only_call_names("fn owner() { prop_assert_eq!(super::owner(100),90); assert_eq!(super::owner(100),90); }").contains("owner"));
}

#[test]
fn malformed_property_delimiters_keep_the_remaining_suffix_opaque() {
    for source in [
        "proptest! { ([)\n#[test] fn phantom() { owner(1); }",
        "quickcheck! {\n#[test] fn phantom() { owner(1); }",
    ] {
        let macros = opaque_property_macros(source);
        assert_eq!(macros.len(), 1);
        assert_eq!(macros[0].range.end, source.len());
        assert!(
            outside_property_macros(source, &macros).all(|(_, part)| !part.contains("phantom"))
        );
    }
    let deep = format!(
        "proptest! {{ {}owner(1){} }} fn after() {{}}",
        "(".repeat(257),
        ")".repeat(257)
    );
    assert_eq!(opaque_property_macros(&deep)[0].range.end, deep.len());
}

#[test]
fn property_calls_do_not_survive_crlf_or_multiline_arguments() {
    let body = "fn boundary() {\r\n prop_assert_eq!(\r\n hidden(1),\r\n 1); visible(2);\r\n}\r\n";
    let calls = crate::analysis::extract::extract_call_facts(body, 1);
    assert!(!calls.iter().any(|call| call.name == "hidden"));
    assert!(
        calls
            .iter()
            .any(|call| call.name == "visible" && call.line == 4)
    );
}

#[test]
fn retained_call_text_cannot_reborrow_discarded_same_line_arguments() {
    for body in [
        "fn boundary() { prop_assert_eq!(owner(100,100),90); assert_eq!(owner(90,100),90); }",
        "fn boundary() { assert_eq!(owner(90,100),90); prop_assert_eq!(owner(100,100),90); }",
        r##"fn boundary() { let note = r#"é [( ]"#; /* λ */ prop_assert_eq!(owner(100,100),90); assert_eq!(owner(90,100),90); }"##,
    ] {
        let calls = crate::analysis::extract::extract_call_facts(body, 1);
        assert!(calls.iter().any(|call| call.name == "owner"));
        for owner in calls.iter().filter(|call| call.name == "owner") {
            assert!(!owner.text.contains("owner(100,100)"));
            assert!(owner.text.contains("owner(90,100)"));
            assert_eq!(owner.text.len(), body.trim().len());
            assert_eq!(
                owner.text.find("owner(90,100)"),
                body.trim().find("owner(90,100)")
            );
        }
    }
}

#[test]
fn fallback_property_tokens_do_not_create_functions_or_oracles() {
    let source = "invalid rust;\nproptest! {\n#[test]\nfn phantom() { assert_eq!(owner(1),1); }\n}\n#[test]\nfn ordinary() { proptest! { assert_eq!(hidden(1),1); } assert_eq!(visible(1),1); }\n";
    let facts = crate::analysis::syntax::lexical::summarize_file_lexically(
        std::path::PathBuf::from("tests/opaque.rs"),
        source.to_string(),
    );
    assert!(facts.used_lexical_fallback);
    assert_eq!(facts.tests.len(), 1);
    assert_eq!(facts.tests[0].name, "ordinary");
    assert_eq!(facts.functions.len(), 1);
    assert!(
        facts.tests[0]
            .assertions
            .iter()
            .all(|oracle| !oracle.text.contains("hidden"))
    );
    assert!(
        facts.tests[0]
            .assertions
            .iter()
            .any(|oracle| oracle.text.contains("visible"))
    );
    assert!(
        facts
            .file_calls()
            .iter()
            .all(|call| call.name != "hidden" && call.name != "owner")
    );
}
