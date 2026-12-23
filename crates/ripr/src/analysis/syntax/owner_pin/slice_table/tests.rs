#![cfg(not(ripr_lib_test_skip = "analysis::syntax"))]
use super::*;

fn table(body: &str) -> String {
    format!(
        "fn t() {{\n    let rows: [&[u64]; 2] = [&[1], &[2, 3]];\n    for s in rows {{\n        {body}\n    }}\n}}"
    )
}

fn column(text: &str) -> Option<(Vec<String>, String, usize)> {
    constant_table_call_column(text, "mean", 0)
}

#[test]
fn eager_table_call_yields_rows_call_text_and_assertion_count() {
    let rows = vec!["&[1]".to_string(), "&[2, 3]".to_string()];
    assert_eq!(
        column(&table("let r = mean(s); assert!(r > 0); assert_eq!(r, 1);")),
        Some((rows.clone(), "mean(s)".to_string(), 2))
    );
    assert_eq!(
        column(&table("let _ = mean(s);")),
        Some((rows, "mean(s)".to_string(), 0))
    );
}

#[test]
fn suspended_nested_or_unresolved_control_flow_refuses_the_table() {
    for body in [
        "let r = mean(s)?; assert!(r > 0);",
        "let c = || mean(s); let _ = c();",
        "loop { let _ = mean(s); break; }",
        "while false { let _ = mean(s); }",
        "let r = mean(s); other(); assert!(r > 0);",
        "let r = mean(s); println!(\"{r}\");",
        "let _ = mean(s); let _ = mean(s);",
        "let r = foo::mean(s); assert!(r > 0);",
        "let r = mean(s); let alias = mean; assert!(r > 0);",
    ] {
        assert_eq!(column(&table(body)), None, "{body}");
    }
    let asynchronous = table("let _ = mean(s);").replacen("fn t", "async fn t", 1);
    assert_eq!(column(&asynchronous), None);
}

#[test]
fn non_path_arguments_and_missing_parameters_are_refused() {
    let text = table("let _ = mean(s);");
    assert_eq!(constant_table_call_column(&text, "mean", 1), None);
    assert_eq!(
        constant_table_call_column(&table("let _ = mean(&s);"), "mean", 0),
        None
    );
    assert_eq!(
        constant_table_call_column(&table("let _ = mean(rows::s);"), "mean", 0),
        None
    );
    assert_eq!(constant_table_call_column("not rust {", "mean", 0), None);
}

#[test]
fn column_bounds_refuse_oversized_tables() {
    let many = vec!["&[1]"; 65].join(", ");
    let wide = format!("&[{}]", vec!["1"; 2100].join(", "));
    for rows in [many, wide] {
        let text =
            format!("fn t() {{ let rows = [{rows}]; for s in rows {{ let _ = mean(s); }} }}");
        assert_eq!(column(&text), None);
    }
    let sixty_four = vec!["&[1]"; 64].join(", ");
    let text =
        format!("fn t() {{ let rows = [{sixty_four}]; for s in rows {{ let _ = mean(s); }} }}");
    assert_eq!(column(&text).map(|(rows, _, _)| rows.len()), Some(64));
}

#[test]
fn assertion_operands_may_read_only_the_column_or_result() {
    for body in [
        "let r = mean(s); assert!(r > 0);",
        "let r = mean(s); assert!(s.iter().min().unwrap() > &0);",
        "let r = mean(s); assert!(s.iter().max().unwrap_or(&0) > &0);",
    ] {
        assert!(column(&table(body)).is_some(), "{body}");
    }
    for body in [
        "let r = mean(s); assert!(other > 0);",
        "let r = mean(s); assert!(helper(r));",
        "let r = mean(s); assert!(s[0] > 0);",
        "let r = mean(s); assert!(s.len() > 0);",
        "let r = mean(s); assert!(s.iter::<u8>().count() > 0);",
        "let r = mean(s); assert!(s.iter().min().unwrap_or(&mut 0) > &0);",
        "let r = mean(s); assert!(s.iter().min().unwrap_or(&x) > &0);",
        "let r = mean(s); assert!(Point { x: r }.x > 0);",
    ] {
        assert_eq!(column(&table(body)), None, "{body}");
    }
}

#[test]
fn unwrap_needs_every_row_to_be_nonempty() {
    let body = "let r = mean(s); assert!(s.iter().min().unwrap() > &0);";
    assert!(column(&table(body)).is_some());
    let with_empty = table(body).replace("&[1]", "&[]");
    assert_eq!(column(&with_empty), None);
    let guarded = with_empty.replace(
        "s.iter().min().unwrap() > &0",
        "s.iter().min().unwrap_or(&0) >= &0",
    );
    assert!(column(&guarded).is_some());
}

#[test]
fn owner_references_count_identifier_uses_in_clean_source() {
    assert_eq!(
        owner_reference_count("fn mean() {}\nfn t() { mean(); }", "mean"),
        Some(2)
    );
    assert_eq!(owner_reference_count("fn r#mean() {}", "mean"), Some(1));
    assert_eq!(owner_reference_count("fn other() {}", "mean"), Some(0));
    assert_eq!(
        owner_reference_count("fn t() { assert_eq!(mean(1), 0); }", "mean"),
        Some(1)
    );
}

#[test]
fn owner_references_are_unknown_when_hidden_uses_are_possible() {
    for source in [
        "use crate::mean;",
        "use super::mean;\nfn t() { mean(); }",
        "trait T {}",
        "impl S {}",
        "type A = u8;",
        "extern crate foo;",
        "fn t() { unknown!(mean); }",
        "fn t() { assert!(mean!()); }",
        "#[proc_attr]\nfn mean() {}",
        "#[doc = \" mean(&[]);\"]\nfn x() {}",
        "/** mean(&[]) */\nfn mean() {}",
        "//! ```\n//! mean(&[]);\n//! ```\nfn x() {}",
        "///     mean(&[]);\nfn x() {}",
        "not rust {",
    ] {
        assert_eq!(owner_reference_count(source, "mean"), None, "{source}");
    }
    // Test-only attributes and the parent glob import are the admitted ones.
    let admitted = "use super::*;\n#[cfg(test)]\nmod m { #[test] fn t() { mean(); } }";
    assert_eq!(owner_reference_count(admitted, "mean"), Some(1));
    // Built-ins that expand to nothing neither add nor hide a reference (#18073).
    assert_eq!(
        owner_reference_count("#[inline]\nfn mean() {}", "mean"),
        Some(1)
    );
}

#[test]
fn plain_data_definitions_preserve_reference_completeness() {
    for declaration in [
        "enum ChunkError { TooLong, BadDigit }",
        "struct ChunkError { code: u8 }",
        "union ChunkError { code: u8, wide: u16 }",
    ] {
        let source = format!(
            "{declaration}\nfn mean() {{}}\nfn t() {{ assert_eq!(mean(), ()); assert_eq!(mean(), ()); }}"
        );
        assert_eq!(owner_reference_count(&source, "mean"), Some(3));
        for (extra, expected) in [
            ("const POINTER: fn() = mean;", 4),
            ("const POINTER: fn() = r#mean;", 4),
            ("fn alias() { let f = mean; f(); }", 4),
            ("fn shadow() { let mean = || (); mean(); }", 5),
            ("struct Named { mean: u8 }", 4),
        ] {
            assert_eq!(
                owner_reference_count(&format!("{source}\n{extra}"), "mean"),
                Some(expected),
                "{declaration}: {extra}"
            );
        }
        let recursive = source.replace("fn mean() {}", "fn mean() { mean(); }");
        assert_eq!(owner_reference_count(&recursive, "mean"), Some(4));
    }
}

#[test]
fn data_definitions_do_not_relax_unresolved_semantics() {
    for declaration in [
        "struct u8;",
        "enum usize { Value }",
        "union r#bool { value: u8 }",
        "struct str;",
        "struct Error; impl PartialEq for Error {}",
        "type Error = u8;",
        "#[derive(Debug, PartialEq)] enum Error { Bad }",
        "enum Error { Bad } use crate::mean as alias;",
        "enum Error { Bad } fn hidden() { opaque!(mean); }",
    ] {
        let source = format!("{declaration}\nfn mean() {{}}\nfn t() {{ mean(); }}");
        assert_eq!(owner_reference_count(&source, "mean"), None, "{source}");
    }
}
