#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::framework_oracle"))]
use super::*;

#[test]
fn a_field_initializer_line_names_its_field_only() {
    assert_eq!(field_name("    items: items.len(),"), Some("items"));
    assert_eq!(field_name("let total = a::b();"), None);
    assert_eq!(field_name("Err(_) => 3,"), None);
    assert_eq!(field_name("std::env::var(\"X\")"), None);
}

#[test]
fn redaction_selectors_are_the_path_literals_of_the_argument_list() {
    assert_eq!(
        redaction_selectors(
            "record, { \".id\" => \"[id]\", \".meta.at\" => \"[t]\", \"[].n\" => 1 }"
        ),
        Some(vec![".id", ".meta.at", "[].n"])
    );
    assert!(redaction_selectors("record") == Some(vec![]));
}

#[test]
fn redaction_selectors_ignore_match_arms_in_the_snapshotted_value() {
    assert!(
        redaction_selectors("make_record(match kind { \"small\" => 2, _ => 3 })") == Some(vec![])
    );
    assert!(insta_redaction_map("make_record(match kind { \"small\" => 2, _ => 3 })").is_none());
}

#[test]
fn redaction_selectors_read_raw_string_map_keys() {
    assert_eq!(
        redaction_selectors("record, { r#\".id\"# => \"[id]\" }"),
        Some(vec![".id"])
    );
}

#[test]
fn redaction_selectors_handle_unicode_whitespace_and_expression_values() {
    assert_eq!(
        redaction_selectors("record, {\u{0085}\".id\" => \"[id]\",\u{200e}r#\".items\"# => 1 }"),
        Some(vec![".id", ".items"])
    );
    assert_eq!(
        redaction_selectors(
            "record, { /* before key */ \".id\" /* before arrow */ => /* value */ 0, \".items\" => 1 }"
        ),
        Some(vec![".id", ".items"])
    );
    assert_eq!(
        redaction_selectors("record, match /* trivia */ .. { \".id\" => 0 }"),
        Some(vec![".id"])
    );
    assert_eq!(redaction_selectors("record, { SELECTOR => 0 }"), None);
    assert_eq!(redaction_selectors("record, { \".id\" => }"), None);
    assert_eq!(redaction_selectors("record"), Some(vec![]));
    for value in [
        "insta::dynamic_redaction(|value, _| value)",
        "insta::rounded_redaction(2)",
        "choose::<u8, u16>()",
        "|left, right| left + right",
        "-1",
        "1.5",
        "réponse",
        "[1, 2]",
        "{ let text = r#\"}, \".fake\" =>\"#; text }",
        "(/* comma, brace } */ 1, 2)",
    ] {
        let arguments = format!("record, {{ \".first\" => {value}, \".id\" => \"[id]\" }}");
        assert_eq!(
            redaction_selectors(&arguments),
            Some(vec![".first", ".id"]),
            "{value}"
        );
    }
}

#[test]
fn insta_withholds_when_operand_contains_match_but_no_redaction_map() -> Result<(), String> {
    let owner = "make_record";
    let items_change = "items";
    let match_operand = "#[cfg(test)]
mod tests {
    #[test]
    fn snap() {
        insta::assert_json_snapshot!(make_record(match kind { \"small\" => 2, _ => 3 }));
    }
}
";
    assert!(
        insta_field_snapshot_limit(
            &test_named(match_operand, "snap")?,
            items_change,
            owner,
            BindingReach::OwnerCallInInitializer,
            None
        )
        .is_some(),
        "match arms in the operand must not masquerade as a redaction map"
    );
    Ok(())
}

#[test]
fn insta_withholds_an_unredacted_field_and_keeps_the_gap_for_a_redacted_one() -> Result<(), String>
{
    let owner = "make_record";
    let id_change = "id";
    let items_change = "items";
    let snapshot = |args: &str| {
        format!(
            "#[cfg(test)]\nmod tests {{\n    #[test]\n    fn snap() {{\n        let record = make_record(2);\n        insta::assert_json_snapshot!({args});\n    }}\n}}\n"
        )
    };
    let ordinary = snapshot("record, { \".id\" => \"[id]\" }");
    let raw_key = snapshot("record, { r#\".id\"# => \"[id]\" }");
    let whole_object = snapshot("record");
    // The field the map names is replaced in the snapshot: the gap stays.
    for source in [&ordinary, &raw_key] {
        assert!(
            insta_field_snapshot_limit(
                &test_named(source, "snap")?,
                id_change,
                owner,
                BindingReach::OwnerCallInInitializer,
                None
            )
            .is_none(),
            "a redacted field keeps its gap"
        );
    }
    // An unredacted sibling beside a map, and a whole-object snapshot, are
    // serialized into a committed file ripr does not read: withheld.
    for source in [&ordinary, &raw_key, &whole_object] {
        assert!(
            insta_field_snapshot_limit(
                &test_named(source, "snap")?,
                items_change,
                owner,
                BindingReach::OwnerCallInInitializer,
                None
            )
            .is_some(),
            "an unredacted field is withheld"
        );
    }
    Ok(())
}

#[test]
fn macro_arguments_stop_at_the_matching_parenthesis_outside_strings() {
    assert_eq!(
        macro_arguments("a(\")\"), { \".x\" => \"y\" }); tail"),
        Some("a(\")\"), { \".x\" => \"y\" }")
    );
    assert_eq!(macro_arguments("unclosed("), None);
}

#[test]
fn a_literal_operand_is_a_number_string_or_bool() {
    for literal in ["42", "-1", "\"a\"", "true", " false "] {
        assert!(is_literal(literal), "{literal}");
    }
    for other in [
        "expected",
        "f(1)",
        "x + 1",
        "Some(1)",
        "1 + n",
        "0..n",
        "1.max(f())",
    ] {
        assert!(!is_literal(other), "{other}");
    }
}

#[test]
fn a_closure_opens_an_argument_and_an_operator_does_not() {
    assert!(has_closure("v.iter().map(|(_, p)| p).sum()"));
    assert!(has_closure("v.iter().map(move |x| x)"));
    assert!(has_closure("run(|| 1)"));
    assert!(has_closure("let f = |x| x;"));
    assert!(!has_closure("self.a || self.b"));
    assert!(!has_closure("self.a | self.b"));
}

#[test]
fn a_recording_double_is_a_struct_literal_declared_mutable() {
    let before = "let mut rec = Recorder { lines: vec![] };\n";
    assert!(declared_struct_double(before, "rec"));
    assert!(!declared_struct_double(before, "other"));
    assert!(!declared_struct_double(
        "let mut rec = Recorder::default();",
        "rec"
    ));
    assert!(!declared_struct_double("let mut rec = Vec::new();", "rec"));
    assert!(!declared_struct_double("let mut rec = vec![];", "rec"));
    assert!(!declared_struct_double(
        "let rec = Recorder { lines: vec![] };",
        "rec"
    ));
}

#[test]
fn a_field_access_is_an_identifier_that_is_not_called() {
    assert!(is_field_access("lines"));
    assert!(is_field_access("lines.clone()"));
    assert!(is_field_access("é"));
    assert!(!is_field_access("lines.len()"));
    assert!(!is_field_access("lines.is_empty()"));
    assert!(!is_field_access("recorded()"));
    assert!(!is_field_access("0"));
    assert!(!is_field_access(""));
}

fn test_named(source: &str, name: &str) -> Result<TestFact, String> {
    let facts = crate::analysis::rust_index::summarize_file(
        std::path::PathBuf::from("src/lib.rs"),
        source.to_string(),
    );
    facts
        .tests
        .iter()
        .find(|test| test.name == name)
        .cloned()
        .ok_or_else(|| format!("premise: test {name}"))
}

#[test]
fn a_mock_closure_counts_only_when_it_reads_a_named_argument() -> Result<(), String> {
    let source = |closure: &str| {
        format!(
            "#[cfg(test)]
mod tests {{
    #[test]
    fn counts() {{
        let mut mailer = MockMailer::new();
        mailer.expect_send().returning({closure});
        assert_eq!(remind_all(&mailer), 1);
    }}
}}
"
        )
    };
    for (closure, reads) in [
        ("|to, _| to != \"cy\"", true),
        ("|_, body| body.len() > 3", true),
        ("|to: &str, _| to.len() == 2", true),
        ("|_, _| true", false),
        ("|to, _| true", false),
        // The name only appears inside a longer identifier.
        ("|to, _| total > 0", false),
    ] {
        assert_eq!(
            mock_closure_reads_arguments(
                &test_named(&source(closure), "counts")?,
                "mailer.send(user)"
            ),
            reads,
            "{closure}"
        );
    }
    // No `expect_` call: not a mock expectation.
    let plain = "#[cfg(test)]
mod tests {
    #[test]
    fn counts() {
        let f = items.returning(|to, _| to != 1);
        assert_eq!(f, 1);
    }
}
";
    assert!(!mock_closure_reads_arguments(
        &test_named(plain, "counts")?,
        "mailer.send(user)"
    ));
    // The changed line calls a different mocked method.
    assert!(!mock_closure_reads_arguments(
        &test_named(&source("|to, _| to != \"cy\""), "counts")?,
        "mailer.deliver(user)"
    ));
    Ok(())
}

#[test]
fn literal_call_names_read_the_first_literal_of_whole_callees() {
    assert_eq!(
        literal_call_names(
            "std::env::var(\"A\"); env::var_os( \"B\" )",
            &["env::var", "env::var_os"]
        ),
        vec!["A".to_string(), "B".to_string()]
    );
    assert!(literal_call_names("reset_var(\"A\"); set_var(NAME, 1)", &["set_var"]).is_empty());
}

/// `derives_from_owner` at the end of `body`, as masked code.
fn derives(body: &str, operand: &str) -> bool {
    let code = masked(body);
    derives_from_owner(
        &code,
        code.len(),
        operand,
        "row",
        BindingReach::OwnerCallInInitializer,
    )
}

#[test]
fn an_operand_derives_from_the_owner_by_call_or_binding() {
    let body = "let out = row(1); let other = 5;";
    assert!(derives(body, "row(2)"));
    assert!(derives(body, "&out"));
    assert!(derives("let mut out = row(1);", "out"));
    assert!(!derives(body, "other"));
    assert!(!derives(body, "unbound"));
    assert!(!derives(body, "prefix_row(2)"));
}

#[test]
fn a_binding_must_reach_the_assertion_to_derive_from_the_owner() {
    for replaced in [
        "let out = row(1); let out = vec![1];",
        "let out = row(1);\nlet out = vec![1];",
        "let mut out = row(1); out = vec![1];",
        "let mut out = row(1); out += 1;",
        "let out = row(1); if let Some(out) = pick() {",
        "let out = vec![1]; { let out = row(1); }",
        "let out = row(1); { let out = vec![1];",
        "let out = row(1); { let out = vec![1]; } let out = 5;",
        "let out = vec![1];",
        "let out = row(1);\napply(|| {\n    let out = vec![1];",
        "let out = row(1);\nlet f = || {\n    if c {\n        let out = vec![1];",
        "let out = row(1);\n#[inline]\nlet out = vec![1];",
        "let mut out = row(1); std::mem::replace(&mut out, vec![1]);",
        "let mut out = row(1);\nrun(|| { out = vec![1]; });",
        "let mut out = row(1);\nlet taken = std::mem::take(&mut out);",
        "let mut out = row(1);\nlet mut y = 0;\n(out, y) = (vec![1], 1);",
        "let out = row(1);\nrun(|out| {",
        "let out = row(1);\nrun(a, |out| {\n    foo();",
        "let out = row(1);\nlet g = |out| {",
        "let out = row(1);\nitems.iter().for_each(|(i, out)| {",
        "let out = row(1); run(|out| {",
        "let out = row(1);\nfoo(if let Some(out) = p {",
        "let out = row(1);\nrun(|| 1, |out| {",
        "let out = row(1);\nrun(a || b, |out| {",
        "let out = row(1);\nrun(move || (), |out| {",
        "let out = row(1);\nrun(|| {\n  a || b;\n}, |out| {",
        "let out = row(1);\nlet r = foo(a || b, |out| {",
        "let out = row(1);\nrun(a, b || c,\n    |out|\n    {",
        "let out = row(1);\nrun(|out|",
        "let out = row(1);\nrun(a | b, |out| {",
        "let out = row(1);\nrun(FLAG | M, move |out| {",
        "let out = row(1);\nlet r = foo(a | b, |out| -> u8 {",
        "let out = row(1);\nrun(|a| a | 1, |out| {",
        "let out = row(1);\nrun(a ^ b | c, |out| {",
        "let out = row(1);\nrun(f(a | b), |out| {",
        "let out = row(1);\nrun([a | b], |out| {",
        "let out = row(1);\nrun(a || b | c, |out| {",
        "let out = row(1);\nfoo(a, b | c,\n |out|\n {",
        "let out = row(1);\nif let Foo { out, .. } = foo() {",
        "let out = row(1);\nif let Some(Foo { out }) = foo() {",
        "let out = row(1);\nmatch p {\n    Foo { out } =>",
        "let out = row(1);\nmatch p {\n    Some(Foo { out }) => {",
        "let out = row(1);\nfor Foo { out } in v {",
        "let out = row(1);\nrun(|Foo { out }| {",
        "let out = row(1);\nlet g = |Foo { out }| 1;",
        "let out = row(1);\nlet out = |out: usize| {",
        "let out = row(1);\nlet out = if let Some(out) = Some(2usize) {",
        "let out = row(1);\nlet r = if let Some(out) = p {",
        "let out = row(1);\nlet out = |out|",
        "let mut out = row(1);\nlet out = (std::mem::replace(&mut out, vec![1]),",
        "let out = row(1);\nrun(|Foo::<u8> { out }| {",
        "let out = row(1);\nrun(|module::Foo::<fn() -> u8> { out }| {",
        "let out = row(1);\nmatch p {\n    (out, y) => {",
        "let out = row(1);\nmatch p {\n    A => 1,\n    (out, _) if c => {",
        "let out = row(1);\nmatch p {\n    Foo {\n        a,\n        out,\n    } => {",
        "let out = row(1);\nmatch p {\n    Foo { out } if matches!(out, 1) => {",
        "let out = row(1);\nif c && let Some(out) = foo() {",
        "let out = row(1);\nfn inner(out: u8) {",
        "let out = row(1);\nimpl Foo {\n    pub fn m(out: u8) {",
        "let mut out = row(1);\nlet c = || out = 5;",
        "let mut out = row(1);\nlet mut inc = || out += 1;",
        "let mut out = row(1);\nlet y = foo(out = 5,",
        "let mut out = row(1);\nf(&mut r#out);",
        "let mut out = row(1);\naddr_of_mut!(out);",
        "let out = row(1);\nmy_macro! { let out = 5; }",
        "let mut out = row(1);\nlet\nc = || out = 5;",
        "let out = row(1);\nlet/**/out = 7;",
        "let mut out = row(1);\nlet mut/**/out = 7;",
        "let mut out = row(1);\ny = out = 5;",
        "let mut out = row(1);\nfoo(y = 2, out = 5);",
        "let mut out = row(1);\nlet z = [y = 2, out = 5];",
        "let mut out = row(1);\naddr_of_mut![out];",
        "let mut out = row(1);\nlet c = &mut/**/out;",
        "let out = row(1);\nfor\tout in v {",
        "let out = row(1);\nfor/**/(a, out) in v {",
        "let out = row(1);\nfn/**/f(out: u8) {",
        "let out = row(1);\nfor(a, out) in v {",
        "let out = row(1);\nfor(out)in v {",
        "let out = row(1);\nassert_rebind!(out);",
        "let out = row(1);\nmy::dbg!(out);",
        "let out = row(1);\nr#dbg!(out);",
        "let out = row(1);\nuse foo::bump as dbg;\ndbg!(out);",
        "let out = row(1);\nmy ::dbg!(out);",
        "let out = row(1);\nmy::\ndbg!(out);",
        "let out = row(1);\nmy:: dbg!(out);",
        "let out = row(1);\nmy::/**/dbg!(out);",
        "let out = row(1);\nmy ::std::dbg!(out);",
        "let out = row(1);\nuse foo::bump as r#dbg;\ndbg!(out);",
        "let out = row(1);\nuse foo as std;\nstd::dbg!(out);",
        "let out = row(1);\nuse foo as insta;\ninsta::assert_snapshot!(out);",
        "let out = row(1);\nuse foo as expect_test;\nexpect_test::assert_snapshot!(out);",
        "let out = row(1);\nextern crate foo as std;\nstd::dbg!(out);",
        "let out = row(1);\nuse foo as crate;\ndbg!(out);",
        "let out = row(1);\nuse foo as self;\ndbg!(out);",
        "let out = row(1);\nuse foo::*;\ndbg!(out);",
        "let out = row(1);\nuse foo::dbg;\ndbg!(out);",
        "let out = row(1);\nexpect!(out);",
        "let out = row(1);\nrebind!(out);",
        "let out = row(1);\ncrate::rebind!(out);",
        "let out = row(1);\nrebind!{out}",
        "let out = row(1);\nrebind![out];",
        "let out = row(1);\nmylib::set!(out, 5);",
        "let out = row(1);\nfoo(rebind!(out));",
        "let out = row(1);\nfor&out in v {",
        "let out = row(1);\nmacro_rules! m { ($n:ident) => { let $n = 5; }; }\nm!(out);",
        "let out = row(1);\nwhile c && let Some(out) = it.next() {",
        "let out = row(1);\nFoo { out, y } = foo();",
        "let out = row(1);\nSome(out) = foo();",
        "let mut out = row(1);\nout[0] = 5;",
        "let mut out = row(1);\n(*out).y = 5;",
        "let mut out = row(1);\nf(&raw mut out);",
        "let mut out = row(1);\nf(&mut (out));",
        "let mut out = row(1);\nswap(&mut *out, &mut y);",
    ] {
        assert!(!derives(replaced, "out"), "{replaced}");
    }
    // Controls: a closed inner replacement leaves the outer binding.
    for kept in [
        "let out = row(1); { let out = vec![1]; }",
        "let out = row(1); { let other = vec![1]; }",
        "let out = vec![1]; let out = row(1);",
        "let out = vec![1];\nlet out = row(1);",
        "let out = Wrap { items: vec![row(1)] };",
        "let out = row(1);\napply(|| {\n    let out = vec![1];\n});",
        "let out = row(1);\nlet f = || {\n    let other = vec![1];\n};",
        "let out = row(1);\nrun(|other| {",
        "let out = row(1);\nassert_eq!(out.len(), 1);\nrebind!(other);",
        "let out = row(1);\nlet c = || other = 5;",
        "let out = row(1);\nmy_macro! { let other = 5; }",
        "let out = row(1);\nlet out =",
        "let out = row(1);\n#[inline]\nlet out =",
        "let out = row(1);\nlet out = |Foo::<u8> { y }| {",
        "let out = row(1);\nmatch p {\n    (y, z) => {",
        "let out = row(1);\nif c && let Some(y) = foo() {",
        "let out = row(1);\nFoo { y, z } = foo();",
        "let out = row(1);\nif let Foo { other } = foo() {",
        "let out = row(1);\nlet out =",
        "let out = row(1);\nlet out = foo(",
        "let out = row(1);\nmatch p {\n    Foo { other } => {",
        "let out = row(1);\nrun(a | b, |other| {",
        "let out = row(1);\nfoo(if let Some(other) = p {",
        "let out = row(1);\nrun(|| 1, |other| {",
        "let out = row(1);\nrun(|| {\n    foo(out);\n});",
    ] {
        assert!(derives(kept, "out"), "{kept}");
    }
    // The assertion runs before the owner binding is made.
    let body = "let out = vec![1]; check(&out); let out = row(1);";
    let code = masked(body);
    let at = code.find("check").unwrap_or(0);
    assert!(at > 0);
    assert!(!derives_from_owner(
        &code,
        at,
        "out",
        "row",
        BindingReach::OwnerCallInInitializer
    ));
    assert!(derives_from_owner(
        &code,
        code.len(),
        "out",
        "row",
        BindingReach::OwnerCallInInitializer
    ));
}

#[test]
fn a_commented_or_quoted_binding_is_not_a_binding() {
    for hidden in [
        "// let out = row(1);\nlet out = vec![1];",
        "/* a /* b */ let out = row(1); */ let out = vec![1];",
        "let note = r#\"let out = row(1);\"#; let out = vec![1];",
    ] {
        assert!(!derives(hidden, "out"), "{hidden}");
    }
    // The commented line is the only difference from a live binding.
    assert!(derives("let out = row(1); // note\n", "out"));
    // A commented replacement does not replace.
    assert!(derives("let out = row(1);\n// let out = vec![1];", "out"));
}

#[test]
fn commented_or_quoted_writes_are_not_writes() {
    assert!(literal_call_sites("// std::env::remove_var(\"APP\");", &["remove_var"]).is_empty());
    assert!(literal_call_sites("/* a /* b */ set_var(\"APP\", 1) */", &["set_var"]).is_empty());
    assert!(literal_call_sites("let n = r#\"set_var(\"APP\")\"#;", &["set_var"]).is_empty());
    assert_eq!(
        literal_call_sites("x(); remove_var(\"APP\");", &["remove_var"]),
        vec![("APP".to_string(), 5)]
    );
}

#[test]
fn arguments_split_at_top_level_commas_only() {
    let text = "a, f(x, y), {k => v}";
    let parts: Vec<&str> = split_arguments(text)
        .into_iter()
        .map(|(from, to)| &text[from..to])
        .collect();
    assert_eq!(parts, vec!["a", " f(x, y)", " {k => v}"]);
}

#[test]
fn names_match_whole_identifiers() {
    assert!(contains_name("to != x", "to"));
    assert!(!contains_name("total != x", "to"));
}
