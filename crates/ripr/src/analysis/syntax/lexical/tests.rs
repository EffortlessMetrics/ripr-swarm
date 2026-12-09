#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::syntax"))]
use super::*;
use crate::domain::OracleKind;

/// #10363: the declaration table is built once per file, not once per
/// function or assertion, so a large test file stays linear.
#[test]
fn declaration_table_is_built_once_per_file_by_the_lexical_adapter() -> Result<(), String> {
    let mut source = String::from("enum Only { Value }\n");
    for index in 0..40 {
        let test = "#[test]\nfn tN() {\n    assert_eq!(N, N);\n    assert!(matches!(make(), Only::Value));\n}\n";
        source.push_str(&test.replace('N', &index.to_string()));
    }
    let before = crate::analysis::extract::table_builds();
    let facts = LexicalRustSyntaxAdapter.summarize_file(Path::new("src/lib.rs"), &source)?;
    let builds = crate::analysis::extract::table_builds() - before;
    if builds != 1 {
        return Err(format!("40 tests built {builds} declaration tables"));
    }
    // The table must be the file's own: `Only` is a single-variant enum there,
    // so the matches! assertion reads as a weak relational check.
    let weak = facts.tests.iter().all(|test| {
        test.assertions
            .iter()
            .any(|fact| fact.kind == crate::domain::OracleKind::RelationalCheck)
    });
    if !weak {
        return Err("an assertion was not read against the file's own enum".to_string());
    }
    // A file with no assertion never needs a table.
    let before = crate::analysis::extract::table_builds();
    LexicalRustSyntaxAdapter
        .summarize_file(Path::new("src/lib.rs"), "pub fn f() -> i32 { 1 }\n")?;
    if crate::analysis::extract::table_builds() != before {
        return Err("a file without assertions built a declaration table".to_string());
    }
    Ok(())
}

/// #11895: a brace inside a string literal or comment does not move the
/// end of a function body. An unbalanced `"{"` used to open a body that
/// ran to the end of the file, so every later test became part of it.
#[test]
fn lexical_body_end_ignores_braces_in_strings_and_comments() -> Result<(), String> {
    let facts = LexicalRustSyntaxAdapter.summarize_file(
        Path::new("src/lib.rs"),
        "#![feature(test)]\n#[test]\nfn first() {\n    // open {\n    let s = \"hello {\";\n    assert_eq!(s, \"hello {\");\n}\n\n#[test]\nfn second() {\n    assert!(true);\n}\n",
    )?;
    let first = facts
        .functions
        .iter()
        .find(|function| function.name == "first")
        .ok_or("first was not found")?;
    if first.end_line != 7 {
        return Err(format!(
            "first must end at its own closing brace (line 7), ended at {}",
            first.end_line
        ));
    }
    let second = facts
        .functions
        .iter()
        .find(|function| function.name == "second")
        .ok_or("second was not found")?;
    if second.start_line != 10 || second.end_line != 12 {
        return Err(format!(
            "second must be its own function, found lines {}..{}",
            second.start_line, second.end_line
        ));
    }
    Ok(())
}

/// #11895 review: a function-shaped line inside a raw string is not a
/// declaration. Its braces are masked, so treating it as one made it
/// swallow the next real function.
#[test]
fn lexical_function_start_ignores_declarations_inside_raw_strings() -> Result<(), String> {
    let facts = LexicalRustSyntaxAdapter.summarize_file(
        Path::new("src/lib.rs"),
        "#![feature(test)]\nconst D: &str = r#\"\nfn decoy() {\n#[test]\n\"#;\n#[test]\nfn actual() {\n    assert!(true);\n}\n",
    )?;
    let names: Vec<(&str, usize, usize)> = facts
        .functions
        .iter()
        .map(|function| {
            (
                function.name.as_str(),
                function.start_line,
                function.end_line,
            )
        })
        .collect();
    if names != vec![("actual", 7, 9)] {
        return Err(format!("expected only actual (7..9), found {names:?}"));
    }
    Ok(())
}

#[test]
fn lexical_adapter_summarizes_functions_tests_and_file_facts() -> Result<(), String> {
    let adapter = LexicalRustSyntaxAdapter;
    let facts = adapter.summarize_file(
        Path::new("src/lib.rs"),
        r#"
pub async fn load_value() -> Result<i32, String> {
    let value = helper(42);
    Ok(value)
}

#[test]
#[cfg(feature = "fast")]

fn checks_value() {
    let result = load_value();
    assert!(result.is_ok());
}
"#,
    )?;

    assert_eq!(facts.functions.len(), 2);
    assert!(
        facts
            .functions
            .iter()
            .any(|function| function.name == "load_value")
    );
    assert!(facts.tests.iter().any(|test| test.name == "checks_value"));
    assert!(facts.file_calls().iter().any(|call| call.name == "helper"));
    assert!(
        facts
            .returns
            .iter()
            .any(|ret| ret.text.contains("Ok(value)"))
    );
    assert!(facts.literals.iter().any(|literal| literal.value == "42"));
    assert!(
        facts
            .tests
            .iter()
            .flat_map(|test| test.assertions.iter())
            .any(|assertion| assertion.kind == OracleKind::SmokeOnly)
    );
    Ok(())
}

#[test]
fn lexical_adapter_discloses_fallback_and_empty_probe_shapes() -> Result<(), String> {
    // #2698: the lexical adapter must honestly report used_lexical_fallback
    // and must not fabricate probe_shapes (shape extraction is parser-only).
    let adapter = LexicalRustSyntaxAdapter;
    let facts = adapter.summarize_file(
        Path::new("src/lib.rs"),
        "pub fn example() -> bool { true }\n",
    )?;
    assert!(
        facts.used_lexical_fallback,
        "lexical adapter must set used_lexical_fallback = true"
    );
    assert!(
        facts.probe_shapes.is_empty(),
        "lexical adapter must not fabricate probe_shapes (parser-only extraction)"
    );
    Ok(())
}

#[test]
fn lexical_adapter_ignores_unannotated_helpers_in_test_files() -> Result<(), String> {
    let adapter = LexicalRustSyntaxAdapter;
    let facts = adapter.summarize_file(
        Path::new("tests/integration.rs"),
        r#"
fn helper() {
    run().unwrap();
}

#[test]
fn integration_smoke() {
    run().unwrap();
}
"#,
    )?;

    assert_eq!(facts.functions.len(), 2);
    assert_eq!(facts.tests.len(), 1);
    assert_eq!(facts.tests[0].name, "integration_smoke");
    assert!(
        facts.tests[0]
            .assertions
            .iter()
            .any(|assertion| assertion.kind == OracleKind::SmokeOnly)
    );
    Ok(())
}

#[test]
fn lexical_adapter_changed_nodes_deduplicates_overlapping_test_ranges() -> Result<(), String> {
    let adapter = LexicalRustSyntaxAdapter;
    let facts = adapter.summarize_file(
        Path::new("src/lib.rs"),
        r#"
#[test]
fn checks_value() {
    assert_eq!(1, 1);
}
"#,
    )?;

    let ranges = [
        TextRange {
            start_line: 3,
            start_column: 1,
            end_line: 3,
            end_column: 40,
        },
        TextRange {
            start_line: 4,
            start_column: 1,
            end_line: 4,
            end_column: 40,
        },
    ];
    let nodes = adapter.changed_nodes(
        crate::analysis::facts::FactSlice::from_slice(&facts.functions),
        &ranges,
    );

    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].kind, "test_function");
    assert_eq!(
        nodes[0].owner.as_ref().map(|owner| owner.0.as_str()),
        Some("src/lib.rs::checks_value")
    );
    Ok(())
}

#[test]
fn lexical_test_attributes_tolerate_whitespace_and_trailing_comments() {
    assert!(trimmed_declares_test_attribute(
        "#[tokio::test ]",
        "tokio::test"
    ));
    assert!(trimmed_declares_test_attribute(
        "#[async_std::test /* note */]",
        "async_std::test"
    ));
    assert!(trimmed_declares_test_attribute(
        "#[tokio::test (flavor = \"multi_thread\")]",
        "tokio::test"
    ));
    assert!(!trimmed_declares_test_attribute(
        "#[async_std::test_support]",
        "async_std::test"
    ));
    assert!(trimmed_declares_test_attribute(
        "#[::actix_rt::test]",
        "actix_rt::test"
    ));
    assert!(!trimmed_declares_test_attribute(
        "#[actix_web::rt::test]",
        "actix_web::test"
    ));
}

#[test]
fn lexical_bodies_keep_normalized_text_without_sharing() {
    // #5415 step 2: lexical bodies rejoin line slices with `\n`, so a
    // CRLF file's body is not a verbatim substring. It stays owned
    // with byte-identical content rather than sharing a wrong span.
    let facts = summarize_file_lexically(
        PathBuf::from("src/lib.rs"),
        "fn alpha() -> i32 {\r\n    7\r\n}\r\n".to_string(),
    );
    assert_eq!(facts.functions.len(), 1);
    assert_eq!(
        facts.functions[0].body.as_str(),
        "fn alpha() -> i32 {\n    7\n}\n"
    );
    assert_eq!(facts.functions[0].body.shared_source(), None);
}
