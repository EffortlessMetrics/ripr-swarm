#![cfg(not(ripr_lib_test_skip = "analysis::rust_index"))]
use super::*;

#[test]
fn find_owner_function_resolves_normalized_seam_paths() {
    let facts = summarize_file(
        PathBuf::from("src\\pricing.rs"),
        "fn apply_discount(amount: i32, threshold: i32) -> i32 { \
                 if amount >= threshold { amount - 10 } else { amount } }\n"
            .to_string(),
    );
    let mut index = RustIndex::default();
    index.insert_file_only(PathBuf::from("src\\pricing.rs"), facts);
    // Repo seams carry `/`-normalized file identity; on Linux this is
    // not component-equal to the `\`-separator index key, so the
    // direct lookup misses and the normalized fallback must resolve.
    let owner = find_owner_function(&index, Path::new("src/pricing.rs"), 1);
    assert_eq!(owner.map(|f| f.name.as_str()), Some("apply_discount"));
}

#[test]
fn file_owner_lookup_matches_the_per_line_scan() -> Result<(), String> {
    let template = summarize_file(PathBuf::from("src/lib.rs"), "fn t() {}\n".to_string())
        .functions
        .into_iter()
        .next()
        .ok_or("template function not parsed")?;
    let function = |name: &str, start_line: usize, end_line: usize| FunctionSummary {
        name: name.to_string(),
        start_line,
        end_line,
        ..template.clone()
    };
    // Listed out of start order, with nesting, a gap, two functions
    // opening on one line (the later-listed one must win, as with
    // `max_by_key`), a long outer function whose nested children end
    // before its tail, and a function after every other one ends.
    let functions = vec![
        function("tail", 40, 41),
        function("outer", 2, 30),
        function("child_a", 3, 5),
        function("child_b", 7, 9),
        function("grandchild", 8, 8),
        function("same_line_first", 12, 12),
        function("same_line_second", 12, 12),
        function("same_start_wide", 14, 20),
        function("same_start_narrow", 14, 15),
        function("lone", 33, 35),
    ];
    // Enough functions, in mixed order, that an unstable sort reorders
    // equal start lines (checked: `sort_unstable_by_key` fails here).
    let mut functions = functions;
    for i in 0..32 {
        functions.insert(0, function(&format!("pad_{i}"), 100 - i, 100 - i));
        functions.push(function(&format!("tie_{i}"), 44, 45 - i % 2));
    }
    let lookup = FileOwnerLookup::new(&functions);
    let mut owned = 0;
    for line in 0..=101 {
        let expected = functions
            .iter()
            .filter(|f| f.start_line <= line && line <= f.end_line)
            .max_by_key(|f| f.start_line);
        let actual = lookup.owner(line);
        assert_eq!(
            actual.map(|f| f.name.as_str()),
            expected.map(|f| f.name.as_str()),
            "line {line}"
        );
        owned += usize::from(actual.is_some());
    }
    // The layout exercises owners, gaps and ties, not an empty file.
    assert_eq!(
        lookup.owner(12).map(|f| f.name.as_str()),
        Some("same_line_second")
    );
    assert_eq!(
        lookup.owner(15).map(|f| f.name.as_str()),
        Some("same_start_narrow")
    );
    assert_eq!(
        lookup.owner(16).map(|f| f.name.as_str()),
        Some("same_start_wide")
    );
    assert_eq!(lookup.owner(25).map(|f| f.name.as_str()), Some("outer"));
    assert_eq!(lookup.owner(31), None);
    assert_eq!(lookup.owner(45).map(|f| f.name.as_str()), Some("tie_30"));
    assert!(owned > 30, "only {owned} lines had an owner");
    Ok(())
}

/// #14139: a per-owner decision attaches only when no other function
/// starts or ends on the shape's lines; an enclosing function does not
/// make a nested owner ambiguous.
#[test]
fn owns_lines_alone_refuses_lines_shared_with_another_function() -> Result<(), String> {
    let template = summarize_file(PathBuf::from("src/lib.rs"), "fn t() {}\n".to_string())
        .functions
        .into_iter()
        .next()
        .ok_or("template function not parsed")?;
    let function = |name: &str, start_line: usize, end_line: usize| FunctionSummary {
        name: name.to_string(),
        start_line,
        end_line,
        ..template.clone()
    };
    let functions = vec![
        function("outer", 2, 30),
        function("child_a", 3, 5),
        function("child_b", 7, 9),
        function("grandchild", 8, 8),
        function("same_line_first", 12, 12),
        function("same_line_second", 12, 12),
        function("same_start_wide", 14, 20),
        function("same_start_narrow", 14, 15),
    ];
    let lookup = FileOwnerLookup::new(&functions);
    let alone = |first: usize, last: usize| -> Result<bool, String> {
        let owner = lookup
            .owner(first)
            .ok_or_else(|| format!("no owner on line {first}"))?;
        Ok(lookup.owns_lines_alone(owner, first, last))
    };
    // Nested owners inside an enclosing function stay unambiguous.
    assert!(alone(4, 4)?);
    assert!(alone(8, 8)?);
    assert!(alone(25, 25)?);
    assert!(alone(16, 17)?);
    // Two functions on one line, or another function starting or ending
    // on one of the shape's lines, leave the owner ambiguous.
    assert!(!alone(12, 12)?);
    assert!(!alone(14, 14)?);
    assert!(!alone(5, 7)?);
    Ok(())
}

#[test]
fn is_test_file_judges_foreign_separator_forms_like_native_ones() {
    assert!(is_test_file(Path::new("tests\\pricing_test.rs")));
    assert!(is_test_file(Path::new("tests/pricing_test.rs")));
    assert!(is_test_file(Path::new("crates\\demo\\tests\\main.rs")));
    assert!(!is_test_file(Path::new("src\\pricing.rs")));
    // A `tests`-prefixed sibling directory name stays production.
    assert!(!is_test_file(Path::new("testing\\pricing.rs")));
}

#[test]
fn path_may_hold_unindexed_rust_tests_recognizes_test_paths_not_inline_modules() {
    assert!(path_may_hold_unindexed_rust_tests(Path::new(
        "tests/pricing.rs"
    )));
    assert!(path_may_hold_unindexed_rust_tests(Path::new(
        "src/tests.rs"
    )));
    assert!(path_may_hold_unindexed_rust_tests(Path::new(
        "src/foo_test.rs"
    )));
    assert!(!path_may_hold_unindexed_rust_tests(Path::new("src/lib.rs")));
}

#[test]
fn source_may_hold_rust_tests_reads_test_attributes() {
    for source in [
        "pub fn f() {}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() {}\n}\n",
        "#![cfg(test)]\nfn t() {}\n",
        "#[cfg(all(test, unix))]\nmod tests {}\n",
        "    #[tokio::test]\n    async fn t() {}\n",
        "#[test_case(1)]\nfn t(x: u8) {}\n",
        "#[rstest]\nfn t() {}\n",
    ] {
        assert!(source_may_hold_rust_tests(source), "{source}");
    }
    for source in [
        "pub fn f() {}\n",
        "#[derive(Debug)]\npub struct Latest;\n",
        "#[serde(rename = \"latest\")]\npub struct S;\n",
        "// a test helper lives elsewhere\npub fn testing() {}\n",
    ] {
        assert!(!source_may_hold_rust_tests(source), "{source}");
    }
}

#[test]
fn unindexed_file_may_hold_rust_tests_reads_inline_modules_and_fails_closed() -> Result<(), String>
{
    let root = std::env::temp_dir().join(format!("ripr-unindexed-tests-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("src/util.rs"),
        "pub fn f() {}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() {}\n}\n",
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(root.join("src/plain.rs"), "pub fn g() {}\n").map_err(|e| e.to_string())?;
    let inline = unindexed_file_may_hold_rust_tests(&root, Path::new("src/util.rs"));
    let plain = unindexed_file_may_hold_rust_tests(&root, Path::new("src/plain.rs"));
    let missing = unindexed_file_may_hold_rust_tests(&root, Path::new("src/gone.rs"));
    let _ = std::fs::remove_dir_all(&root);
    assert!(inline, "inline #[cfg(test)] module must count");
    assert!(!plain, "a file without test attributes must not count");
    assert!(missing, "an unreadable file must fail closed");
    Ok(())
}

#[test]
#[cfg(unix)]
fn find_owner_function_fails_closed_on_non_utf8_fallback() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let facts = summarize_file(
        PathBuf::from(OsStr::from_bytes(b"src/pricing_\xff.rs")),
        "fn apply_discount(amount: i32) -> i32 { amount }\n".to_string(),
    );
    let mut index = RustIndex::default();
    index.insert_file_only(
        PathBuf::from(OsStr::from_bytes(b"src/pricing_\xff.rs")),
        facts,
    );
    // A query whose lossy rendering collides with the indexed key
    // must not attribute the owner through lossy text: the fallback
    // requires valid UTF-8 on both sides.
    let colliding = Path::new(OsStr::from_bytes(b"src\\pricing_\xfe.rs"));
    assert_eq!(
        find_owner_function(&index, colliding, 1).map(|f| f.name.as_str()),
        None
    );
}

#[test]
fn finds_tests_and_assertions() {
    let file = summarize_file(
        PathBuf::from("src/lib.rs"),
        r#"
#[test]
fn checks_error() {
    let result = parse("x");
    assert!(result.is_err());
}
"#
        .to_string(),
    );
    assert_eq!(file.tests.len(), 1);
    assert_eq!(file.tests[0].assertions.len(), 1);
    assert_eq!(file.tests[0].assertions[0].kind, OracleKind::BroadError);
    assert_eq!(file.tests[0].assertions[0].strength, OracleStrength::Weak);
}

#[test]
fn classifies_exact_error_variants_separately_from_broad_error_shapes() {
    let exact = classify_assertion("assert_matches!(result, Err(AuthError::RevokedToken));");
    let broad = classify_assertion("assert_matches!(result, Err(_));");
    let ok_pattern = classify_assertion("assert_matches!(result, Ok(Value::Ready));");

    assert_eq!(exact.kind, OracleKind::ExactErrorVariant);
    assert_eq!(exact.strength, OracleStrength::Strong);
    assert_eq!(broad.kind, OracleKind::BroadError);
    assert_eq!(broad.strength, OracleStrength::Weak);
    assert_eq!(ok_pattern.kind, OracleKind::ExactValue);
    assert_eq!(ok_pattern.strength, OracleStrength::Strong);
}

#[test]
fn snapshot_macro_detection_uses_invocation_boundaries() {
    assert!(contains_macro_invocation(
        "insta::assert_snapshot!(value)",
        "assert_snapshot!"
    ));
    assert!(contains_macro_invocation(
        "assert_snapshot! (value)",
        "assert_snapshot!"
    ));
    assert!(contains_macro_invocation(
        "assert_snapshot![value]",
        "assert_snapshot!"
    ));
    assert!(contains_macro_invocation(
        "assert_snapshot!{value}",
        "assert_snapshot!"
    ));
    assert!(!contains_macro_invocation(
        "my_assert_snapshot!(value)",
        "assert_snapshot!"
    ));
    assert!(!contains_macro_invocation(
        "assert_snapshot_extra!(value)",
        "assert_snapshot!"
    ));
    assert!(!contains_macro_invocation(
        "assert_snapshot!value",
        "assert_snapshot!"
    ));
    assert!(!contains_macro_invocation(
        "assert_snapshot! value",
        "assert_snapshot!"
    ));
}

#[test]
fn classifies_snapshot_mock_relational_smoke_and_unknown_oracles() {
    let snapshot_cases = [
        "insta::assert_snapshot!(rendered);",
        "insta::assert_yaml_snapshot!(payload);",
        "assert_snapshot!(rendered);",
        "assert_json_snapshot!(payload);",
        "assert_debug_snapshot!(payload);",
        "assert_csv_snapshot!(payload);",
        "assert_compact_debug_snapshot!(payload);",
        "assert_compact_json_snapshot!(payload);",
        "assert_binary_snapshot!(artifact);",
        r##"expect![[r#"ok"#]].assert_eq(&rendered);"##,
        r##"expect![[r#"ok"#]].assert_debug_eq(&rendered);"##,
        r##"expect![[r#"ok"#]].assert_json_eq(&rendered);"##,
        r#"expect_file!["snapshots/render.snap"].assert_eq(&rendered);"#,
        r#"expect_file!["snapshots/render.snap"].assert_debug_eq(&rendered);"#,
        r#"expect_file!["snapshots/render.snap"].assert_json_eq(&rendered);"#,
    ];

    for case in snapshot_cases {
        let snapshot = classify_assertion(case);
        assert_eq!(snapshot.kind, OracleKind::Snapshot, "case: {case}");
        assert_eq!(snapshot.strength, OracleStrength::Medium, "case: {case}");
    }

    let bare_expect_file = classify_assertion(r#"let expected = expect_file!["render.snap"];"#);
    let non_snapshot_method = classify_assertion("helper.assert_eq(&rendered);");
    let non_snapshot_insta_assertion = classify_assertion("insta::assert_redacted!(payload);");
    let unrelated_snapshot_macro = classify_assertion("snapshot!(rendered);");
    let mock = classify_assertion("mock.expect_publish().times(1);");
    let relational = classify_assertion("assert!(total > 0);");
    let smoke = classify_assertion("assert!(result.is_ok());");
    let unknown = classify_assertion("helper_records_observation();");

    assert_ne!(bare_expect_file.kind, OracleKind::Snapshot);
    assert_ne!(non_snapshot_method.kind, OracleKind::Snapshot);
    assert_ne!(non_snapshot_insta_assertion.kind, OracleKind::Snapshot);
    assert_ne!(unrelated_snapshot_macro.kind, OracleKind::Snapshot);
    assert_eq!(mock.kind, OracleKind::MockExpectation);
    assert_eq!(mock.strength, OracleStrength::Medium);
    assert_eq!(relational.kind, OracleKind::RelationalCheck);
    assert_eq!(relational.strength, OracleStrength::Weak);
    assert_eq!(smoke.kind, OracleKind::SmokeOnly);
    assert_eq!(smoke.strength, OracleStrength::Smoke);
    assert_eq!(unknown.kind, OracleKind::Unknown);
    assert_eq!(unknown.strength, OracleStrength::Unknown);
}

#[test]
fn classifies_field_whole_object_side_effect_and_custom_helper_oracles() {
    let field = classify_assertion("assert_eq!(quote.total, 100);");
    let whole_object = classify_assertion("assert_eq!(quote, Quote { total: 100 });");
    let side_effect = classify_assertion("assert!(events.published().contains(&Event::Sent));");
    let custom_helper = classify_assertion("assert_total_matches(&quote, 100);");
    let opaque_helper = classify_assertion("assert_discount_is_valid(&quote);");
    let duplicated_equality = classify_assertion("assert_eq!(quote.total, quote.total);");
    let mock_setup = classify_assertion("let mock_service = MockPublisher::new();");
    let mock_expectation = classify_assertion("mock_service.expect_publish().times(1);");

    assert_eq!(field.kind, OracleKind::ExactValue);
    assert_eq!(field.strength, OracleStrength::Strong);
    assert_eq!(whole_object.kind, OracleKind::WholeObjectEquality);
    assert_eq!(whole_object.strength, OracleStrength::Strong);
    assert_eq!(side_effect.kind, OracleKind::MockExpectation);
    assert_eq!(side_effect.strength, OracleStrength::Medium);
    assert_eq!(custom_helper.kind, OracleKind::ExactValue);
    assert_eq!(custom_helper.strength, OracleStrength::Strong);
    assert_eq!(opaque_helper.kind, OracleKind::Unknown);
    assert_eq!(opaque_helper.strength, OracleStrength::Unknown);
    assert_eq!(duplicated_equality.kind, OracleKind::RelationalCheck);
    assert_eq!(duplicated_equality.strength, OracleStrength::Weak);
    assert_eq!(mock_setup.kind, OracleKind::Unknown);
    assert_eq!(mock_setup.strength, OracleStrength::Unknown);
    assert_eq!(mock_expectation.kind, OracleKind::MockExpectation);
    assert_eq!(mock_expectation.strength, OracleStrength::Medium);
}

#[test]
fn classifies_only_clear_custom_helpers_as_exact_value_oracles() {
    for exact in [
        "assert_total_matches(&quote, 100);",
        "helpers::assert_amount_equal(actual, 100);",
        "quote.assert_total_eq(100);",
    ] {
        let oracle = classify_assertion(exact);
        assert_eq!(oracle.kind, OracleKind::ExactValue, "case: {exact}");
        assert_eq!(oracle.strength, OracleStrength::Strong, "case: {exact}");
    }

    for opaque in [
        "assert_valid_quote(&quote);",
        "helpers::assert_discount(&quote);",
        "quote.assert_business_rules();",
    ] {
        let oracle = classify_assertion(opaque);
        assert_eq!(oracle.kind, OracleKind::Unknown, "case: {opaque}");
        assert_eq!(oracle.strength, OracleStrength::Unknown, "case: {opaque}");
    }
}

#[test]
fn classifies_duplicative_equality_as_weak_oracle() {
    for duplicative in [
        "assert_eq!(quote.total, quote.total);",
        "assert_eq!(render(actual), render(actual), \"same expression\");",
        "assert_ne!(status, status);",
    ] {
        let oracle = classify_assertion(duplicative);
        assert_eq!(
            oracle.kind,
            OracleKind::RelationalCheck,
            "case: {duplicative}"
        );
        assert_eq!(oracle.strength, OracleStrength::Weak, "case: {duplicative}");
    }

    let exact = classify_assertion("assert_eq!(quote.total, 100);");
    assert_eq!(exact.kind, OracleKind::ExactValue);
    assert_eq!(exact.strength, OracleStrength::Strong);
}

#[test]
fn parser_adapter_extracts_custom_helper_and_side_effect_oracles() -> Result<(), String> {
    let adapter = RaRustSyntaxAdapter;
    let facts = adapter.summarize_file(
        Path::new("tests/oracle_shape.rs"),
        r#"
#[test]
fn event_is_published() {
    publish_message();
    let mock_service = MockPublisher::new();
    assert_event_published("invoice.created");
    mock_service.expect_publish().times(1);
}
"#,
    )?;

    let test = facts
        .tests
        .iter()
        .find(|test| test.name == "event_is_published")
        .ok_or_else(|| "expected test fact".to_string())?;
    assert!(
        test.assertions
            .iter()
            .any(|oracle| oracle.kind == OracleKind::MockExpectation),
        "parser path should extract side-effect observer oracles: {:?}",
        test.assertions
    );
    assert!(
        test.assertions
            .iter()
            .any(|oracle| oracle.text.contains("assert_event_published")),
        "custom assertion helper should be captured: {:?}",
        test.assertions
    );
    assert!(
        test.assertions
            .iter()
            .all(|oracle| !oracle.text.contains("MockPublisher::new")),
        "mock setup should not be captured as an oracle: {:?}",
        test.assertions
    );
    Ok(())
}

#[test]
fn summarize_file_emits_file_facts() {
    let file = summarize_file(
        PathBuf::from("src/lib.rs"),
        r#"
pub fn parse(input: &str) -> Result<i32, Error> {
    if input == "42" {
        return Ok(42);
    }
    Err(Error::Bad)
}
"#
        .to_string(),
    );

    assert_eq!(file.path, PathBuf::from("src/lib.rs"));
    assert_eq!(file.functions.len(), 1);
    assert_eq!(file.functions[0].name, "parse");
    assert!(file.file_calls().iter().any(|call| call.name == "Ok"));
    assert!(file.returns.iter().any(|fact| fact.text.contains("Ok(42)")));
    assert!(file.literals.iter().any(|fact| fact.value == "42"));
    assert!(
        file.probe_shapes
            .iter()
            .any(|shape| shape.kind == ProbeShapeKind::ReturnValue)
    );
}

#[test]
fn lexical_adapter_exposes_syntax_boundary() -> Result<(), String> {
    let adapter = LexicalRustSyntaxAdapter;
    let facts = adapter.summarize_file(
        Path::new("src/lib.rs"),
        r#"
pub fn price(amount: i32) -> i32 {
    if amount > 10 { amount - 1 } else { amount }
}
"#,
    )?;
    let nodes = adapter.changed_nodes(
        crate::analysis::facts::FactSlice::from_slice(&facts.functions),
        &[TextRange {
            start_line: 3,
            start_column: 5,
            end_line: 3,
            end_column: 40,
        }],
    );

    assert_eq!(facts.functions.len(), 1);
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].kind, "function");
    assert_eq!(
        nodes[0].owner.as_ref().map(|owner| owner.0.as_str()),
        Some("src/lib.rs::price")
    );
    Ok(())
}

#[test]
fn parser_owner_symbols_include_module_paths() -> Result<(), String> {
    let adapter = RaRustSyntaxAdapter;
    let facts = adapter.summarize_file(
        Path::new("src/lib.rs"),
        r#"
mod pricing {
    pub fn score(amount: i32) -> i32 {
        amount + 1
    }
}

mod reporting {
    pub fn score(amount: i32) -> i32 {
        amount + 2
    }
}
"#,
    )?;
    let ids = facts
        .functions
        .iter()
        .map(|function| function.id.0.as_str())
        .collect::<Vec<_>>();

    assert!(ids.contains(&"src/lib.rs::pricing::score"));
    assert!(ids.contains(&"src/lib.rs::reporting::score"));
    Ok(())
}

#[test]
fn parser_owner_symbols_include_impl_targets() -> Result<(), String> {
    let adapter = RaRustSyntaxAdapter;
    let facts = adapter.summarize_file(
        Path::new("src/lib.rs"),
        r#"
struct Discount;

impl Discount {
    pub fn score(&self, amount: i32) -> i32 {
        amount + 1
    }
}

struct Tax;

impl Tax {
    pub fn score(&self, amount: i32) -> i32 {
        amount + 2
    }
}
"#,
    )?;
    let ids = facts
        .functions
        .iter()
        .map(|function| function.id.0.as_str())
        .collect::<Vec<_>>();

    assert!(ids.contains(&"src/lib.rs::impl Discount::score"));
    assert!(ids.contains(&"src/lib.rs::impl Tax::score"));
    Ok(())
}

#[test]
fn changed_nodes_use_module_qualified_owner() -> Result<(), String> {
    let adapter = RaRustSyntaxAdapter;
    let source = r#"
mod pricing {
    pub fn score(amount: i32) -> i32 {
        if amount >= 100 { 90 } else { 100 }
    }
}

mod reporting {
    pub fn score(amount: i32) -> i32 {
        amount + 2
    }
}
"#;
    let facts = adapter.summarize_file(Path::new("src/lib.rs"), source)?;
    let changed_line = line_containing(source, "amount >= 100")?;
    let mut index = RustIndex::default();
    index.insert_file_only(PathBuf::from("src/lib.rs"), facts);
    let nodes = changed_nodes_for_lines(&index, Path::new("src/lib.rs"), &[changed_line]);

    assert_eq!(nodes.len(), 1);
    assert_eq!(
        nodes[0].owner.as_ref().map(|owner| owner.0.as_str()),
        Some("src/lib.rs::pricing::score")
    );
    Ok(())
}

#[test]
fn changed_nodes_preserve_test_owner_under_cfg_module() -> Result<(), String> {
    let adapter = RaRustSyntaxAdapter;
    let source = r#"
#[cfg(test)]
mod tests {
    #[test]
    fn checks_boundary() {
        assert_eq!(discounted_total(100), 90);
    }
}
"#;
    let facts = adapter.summarize_file(Path::new("src/lib.rs"), source)?;
    let changed_line = line_containing(source, "discounted_total")?;
    let mut index = RustIndex::default();
    index.insert_file_only(PathBuf::from("src/lib.rs"), facts);
    let nodes = changed_nodes_for_lines(&index, Path::new("src/lib.rs"), &[changed_line]);

    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].kind, "test_function");
    assert_eq!(
        nodes[0].owner.as_ref().map(|owner| owner.0.as_str()),
        Some("src/lib.rs::tests::checks_boundary")
    );
    Ok(())
}

#[test]
fn parser_adapter_extracts_probe_shapes_from_syntax() -> Result<(), String> {
    let adapter = RaRustSyntaxAdapter;
    let facts = adapter.summarize_file(
        Path::new("src/lib.rs"),
        r#"
pub fn classify(amount: i32, service: &mut Service) -> Result<Quote, Error> {
    if amount >= 100 {
        service.publish(
            Event::Discounted,
        );
        return Ok(Quote {
            total: 90,
        });
    }

    let _marker = match service.kind() {
        "=>" => 1,
        _ => 0,
    };

    let _block_marker = match { service.kind() } {
        "block" => 1,
        _ => 0,
    };

    match amount {
        0 => Err(Error::Zero),
        _ => Ok(Quote { total: amount }),
    }
}
"#,
    )?;
    let kinds = facts
        .probe_shapes
        .iter()
        .map(|shape| shape.kind)
        .collect::<Vec<_>>();

    assert!(kinds.contains(&ProbeShapeKind::Predicate));
    assert!(kinds.contains(&ProbeShapeKind::ReturnValue));
    assert!(kinds.contains(&ProbeShapeKind::ErrorPath));
    assert!(kinds.contains(&ProbeShapeKind::CallDeletion));
    assert!(kinds.contains(&ProbeShapeKind::FieldConstruction));
    assert!(kinds.contains(&ProbeShapeKind::SideEffect));
    assert!(kinds.contains(&ProbeShapeKind::MatchArm));

    let match_shapes = facts
        .probe_shapes
        .iter()
        .filter(|shape| shape.kind == ProbeShapeKind::MatchArm)
        .map(|shape| shape.text.as_str())
        .collect::<Vec<_>>();
    assert!(match_shapes.contains(&"match amount"));
    assert!(match_shapes.contains(&"match service.kind()"));
    assert!(match_shapes.contains(&"match { service.kind() }"));
    assert!(match_shapes.contains(&r#""=>" =>"#));
    assert!(match_shapes.contains(&r#""block" =>"#));
    assert!(match_shapes.contains(&"0 =>"));
    assert!(match_shapes.contains(&"_ =>"));
    assert!(!match_shapes.contains(&"=>"));
    Ok(())
}

#[test]
fn parser_adapter_extracts_multiline_assertion_macro() -> Result<(), String> {
    let adapter = RaRustSyntaxAdapter;
    let facts = adapter.summarize_file(
        Path::new("tests/pricing.rs"),
        r#"
use fixture::discounted_total;

#[test]
#[cfg_attr(feature = "slow", ignore)]
fn exact_boundary_value_is_checked() {
    assert_eq!(
        discounted_total(100, 100),
        90
    );
}
"#,
    )?;

    assert_eq!(facts.tests.len(), 1);
    assert_eq!(facts.tests[0].name, "exact_boundary_value_is_checked");
    assert_eq!(facts.tests[0].start_line, 6);
    assert_eq!(facts.tests[0].assertions.len(), 1);
    assert_eq!(facts.tests[0].assertions[0].line, 7);
    assert_eq!(
        facts.tests[0].assertions[0].strength,
        OracleStrength::Strong
    );
    assert_eq!(facts.tests[0].assertions[0].kind, OracleKind::ExactValue);
    assert!(facts.tests[0].assertions[0].text.contains("assert_eq!"));
    assert!(
        facts.tests[0].assertions[0]
            .text
            .contains("discounted_total(100, 100)")
    );
    Ok(())
}

#[test]
fn parser_adapter_treats_unwrap_and_expect_as_smoke_oracles() -> Result<(), String> {
    let adapter = RaRustSyntaxAdapter;
    let expect_call = format!(r#"    parse("").{}("parse succeeds");"#, "expect");
    let unwrap_call = format!(r#"    parse("42").{}();"#, "unwrap");
    let source = [
        "",
        "#[test]",
        "fn only_smoke_checks_error_path() {",
        expect_call.as_str(),
        unwrap_call.as_str(),
        "}",
        "",
    ]
    .join("\n");
    let facts = adapter.summarize_file(Path::new("tests/errors.rs"), &source)?;

    let assertions = &facts.tests[0].assertions;
    assert_eq!(assertions.len(), 2);
    assert_eq!(assertions[0].kind, OracleKind::SmokeOnly);
    assert_eq!(assertions[0].strength, OracleStrength::Smoke);
    assert_eq!(assertions[1].kind, OracleKind::SmokeOnly);
    assert_eq!(assertions[1].strength, OracleStrength::Smoke);
    assert!(
        assertions
            .iter()
            .any(|assertion| assertion.text.contains("expect"))
    );
    assert!(
        assertions
            .iter()
            .any(|assertion| assertion.text.contains("unwrap"))
    );
    Ok(())
}

/// #6670 review: the oracles the parser and lexical adapters produce
/// follow RIPR-SPEC-0231 rule 1. A negated pattern beside other `&&`
/// conjuncts leaves them to decide the reading, a negation inside `||`
/// caps it at weak, and an inequality-named helper over
/// `matches!(.., Err(..))` never yields an oracle above weak (today
/// neither adapter admits it at all, #5713).
#[test]
fn parser_oracles_follow_spec_0231_rule_1_for_helpers_and_compound_negations() -> Result<(), String>
{
    let source = r#"
#[test]
fn checks() {
    let result = check(20);
    let score = score(2);
    assert_not_equal(matches!(result, Err(E::Bad)), true);
    ensure!(!matches!(result, Err(E::Bad)) && score == 4);
    assert!(!matches!(result, Err(E::Bad)) || matches!(result, Err(E::Other)));
}
"#;
    let adapters: [(&str, &dyn RustSyntaxAdapter); 2] = [
        ("parser", &RaRustSyntaxAdapter),
        ("lexical", &LexicalRustSyntaxAdapter),
    ];
    for (label, adapter) in adapters {
        let facts = adapter.summarize_file(Path::new("tests/inequality.rs"), source)?;
        let test = facts
            .tests
            .iter()
            .find(|test| test.name == "checks")
            .ok_or_else(|| format!("{label}: expected the parsed test"))?;
        let oracle = |needle: &str| {
            test.assertions
                .iter()
                .find(|oracle| oracle.text.contains(needle))
                .map(|oracle| (oracle.kind.clone(), oracle.strength.clone()))
                .ok_or_else(|| format!("{label}: no oracle for {needle}: {:?}", test.assertions))
        };
        assert_eq!(
            oracle("score == 4")?,
            (OracleKind::ExactValue, OracleStrength::Strong),
            "{label}"
        );
        assert_eq!(
            oracle("Err(E::Other)")?,
            (OracleKind::RelationalCheck, OracleStrength::Weak),
            "{label}"
        );
        assert!(
            test.assertions
                .iter()
                .filter(|oracle| oracle.text.contains("assert_not_equal"))
                .all(|oracle| oracle.strength.rank() <= OracleStrength::Weak.rank()),
            "{label}: {:?}",
            test.assertions
        );
    }
    Ok(())
}

/// RIPR-SPEC-0231 rule 8 (#7638): both adapters drop the same
/// never-executed oracle statements and keep the same reached ones.
#[test]
fn parser_and_lexical_oracles_skip_statements_that_never_run() -> Result<(), String> {
    let source = r#"
#[test]
fn dead_branch() {
    if false { check(300).unwrap_err(); }
    if !true {
        assert!(check(301).is_err());
    }
    if false { assert_eq!(score(2), 4); }
    if ready() {
        check(302).unwrap_err();
    }
}

#[test]
fn uncalled_closure() {
    let _never = || check(303).unwrap();
    let never_assert = || assert_eq!(score(4), 8);
    let probe = || check(304).unwrap();
    probe();
}

#[test]
fn after_divergence() {
    check(305).unwrap_err();
    if done() {
        return;
    }
    check(306).unwrap();
    panic!("stop");
    assert_eq!(score(8), 16);
    check(307).unwrap();
}
"#;
    let adapters: [(&str, &dyn RustSyntaxAdapter); 2] = [
        ("parser", &RaRustSyntaxAdapter),
        ("lexical", &LexicalRustSyntaxAdapter),
    ];
    let mut readings = Vec::new();
    for (label, adapter) in adapters {
        let facts = adapter.summarize_file(Path::new("tests/reach.rs"), source)?;
        let mut reading = Vec::new();
        for name in ["dead_branch", "uncalled_closure", "after_divergence"] {
            let test = facts
                .tests
                .iter()
                .find(|test| test.name == name)
                .ok_or_else(|| format!("{label}: expected the parsed test {name}"))?;
            reading.extend(
                test.assertions
                    .iter()
                    .map(|oracle| (oracle.line, oracle.text.clone())),
            );
        }
        let credited = |needle: &str| reading.iter().any(|(_, text)| text.contains(needle));
        // Reached readings, and the strong `assert_eq!` that
        // RIPR-SPEC-0197 execution admission refuses on its own.
        for live in [
            "check(302)",
            "check(304)",
            "check(305)",
            "check(306)",
            "score(2)",
            "score(4)",
        ] {
            assert!(
                credited(live),
                "{label}: {live} must stay an oracle: {reading:?}"
            );
        }
        for dead in [
            "check(300)",
            "check(301)",
            "check(303)",
            "score(8)",
            "check(307)",
        ] {
            assert!(
                !credited(dead),
                "{label}: never-executed oracle {dead} must not be credited: {reading:?}"
            );
        }
        // The lexical adapter keeps a same-line `if` or `let` prefix in
        // its oracle text, so the adapters agree on the credited lines.
        readings.push(
            reading
                .into_iter()
                .map(|(line, _)| line)
                .collect::<Vec<_>>(),
        );
    }
    assert_eq!(
        readings[0], readings[1],
        "parser and lexical adapters agree"
    );
    Ok(())
}

#[test]
fn literal_extraction_keeps_decimal_boundaries_intact() {
    let literals = extract_literals("value >= 1_000u32 && ratio < 2.5f64 && delta == -3_i32");

    assert_eq!(literals, vec!["-3", "1000", "2.5"]);
}

#[test]
fn literal_extraction_ignores_subtraction_operator_without_fabricating_negative_literal() {
    let literals = extract_literals("let remaining = total - discount + total-25;");

    assert_eq!(literals, vec!["25"]);
}

#[test]
fn literal_extraction_preserves_radix_boundaries_without_suffixes() {
    let literals = extract_literals("mask == 0xff_u8 || flags == 0b1010usize || mode == 0o77");

    assert_eq!(literals, vec!["0b1010", "0o77", "0xff"]);
}

#[test]
fn preserves_test_marker_across_stacked_attributes() {
    let file = summarize_file(
        PathBuf::from("src/lib.rs"),
        r#"
#[test]
#[should_panic]
fn panics_on_bad_input() {}

#[test]
#[ignore]
fn slow_but_real_test() {}

#[test]
#[cfg(feature = "foo")]
fn feature_gated_test() {}
"#
        .to_string(),
    );
    let names = file
        .tests
        .iter()
        .map(|test| test.name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        vec![
            "panics_on_bad_input",
            "slow_but_real_test",
            "feature_gated_test"
        ]
    );
}

fn line_containing(source: &str, needle: &str) -> Result<usize, String> {
    match source.lines().position(|line| line.contains(needle)) {
        Some(index) => Ok(index + 1),
        None => Err(format!("missing line containing {needle}")),
    }
}

#[test]
fn lexical_fallback_disclosure_is_stable_and_conservative() {
    let mut index = RustIndex::default();
    for path in ["z.rs", "a.rs"] {
        index.insert_file_only(
            PathBuf::from(path),
            FileFacts {
                path: PathBuf::from(path),
                used_lexical_fallback: true,
                ..FileFacts::default()
            },
        );
    }

    assert_eq!(
        lexical_fallback_disclosure(&index).as_deref(),
        Some(
            "ripr: lexical fallback was used for 2 Rust file(s): a.rs, z.rs; repo seam inventory may under-credit these files because lexical fallback emits no probe shapes."
        )
    );
}

#[test]
fn lexical_fallback_disclosure_escapes_control_characters() {
    let files = vec![
        PathBuf::from("src/line\nreturn\r\t\u{1b}[31m.rs"),
        PathBuf::from("src/unit\u{0007}.rs"),
    ];

    assert_eq!(
        lexical_fallback_disclosure_for_files(&files).as_deref(),
        Some(
            "ripr: lexical fallback was used for 2 Rust file(s): src/line\\nreturn\\r\\t\\x1b[31m.rs, src/unit\\u{0007}.rs; repo seam inventory may under-credit these files because lexical fallback emits no probe shapes."
        )
    );
}

#[test]
fn lexical_fallback_disclosure_escapes_bidi_characters() {
    let files = vec![PathBuf::from("src/gnis\u{202e}rs.rs")];

    let disclosure = lexical_fallback_disclosure_for_files(&files).unwrap_or_default();
    assert!(
        disclosure.contains("src/gnis\\u{202e}rs.rs"),
        "{disclosure}"
    );
    assert!(!disclosure.contains('\u{202e}'), "{disclosure}");
}

#[test]
fn include_resolution_disclosure_names_stable_reason_and_source() {
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        include_limitations: vec![RustIncludeLimitation {
            parent: PathBuf::from("src/lib.rs"),
            line: 7,
            expression: "include!(concat!(...))".to_string(),
            reason_code: "rust_include_dynamic_expression".to_string(),
        }],
        ..Default::default()
    });

    assert_eq!(
        include_resolution_disclosure(&index).as_deref(),
        Some(
            "ripr: 1 Rust include boundary limitation(s): src/lib.rs:7:rust_include_dynamic_expression; affected compilation-unit relations remain fail-closed. This is an analysis-limit note about indexed context, not a finding: no action is needed unless evidence you expected from a listed file is missing."
        )
    );
}

/// An index carrying one include-boundary limitation and `modules`
/// module-composition limitations.
fn limited_index(modules: usize) -> RustIndex {
    let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        include_limitations: vec![RustIncludeLimitation {
            parent: PathBuf::from("src/lib.rs"),
            line: 7,
            expression: "include!(concat!(...))".to_string(),
            reason_code: "rust_include_dynamic_expression".to_string(),
        }],
        ..Default::default()
    });
    for n in 0..modules {
        index.insert_file_only(
            PathBuf::from(format!("src/m{n}.rs")),
            FileFacts {
                role_provenance: crate::analysis::facts::SourceRoleProvenance {
                    edges: Vec::new(),
                    earliest_unresolved_reason: Some("rust_module_ambiguous_parent".to_string()),
                    ..Default::default()
                },
                ..FileFacts::default()
            },
        );
    }
    index
}

#[test]
fn index_limit_disclosures_print_each_family_once_per_run() {
    // The diff index and a cold scoped-inventory index disagree on the
    // module count (#14700); the run keeps only the first index's notes.
    let diff_index = limited_index(2);
    let inventory_index = limited_index(5);
    let expected = vec![
        include_resolution_disclosure(&diff_index).unwrap_or_default(),
        module_composition_disclosure(&diff_index).unwrap_or_default(),
    ];
    assert!(
        expected[1].contains("2 Rust module composition"),
        "{expected:?}"
    );

    let run = IndexDisclosureRun::default();
    let (first, second) = run.scope(|| {
        (
            index_limit_disclosures(&diff_index),
            index_limit_disclosures(&inventory_index),
        )
    });
    assert_eq!(first, expected, "the first index prints both families");
    assert_eq!(second, Vec::<String>::new(), "a later index prints neither");

    // A worker thread sharing the run stays silent too.
    let worker_run = run.clone();
    let worker_index = limited_index(3);
    let from_worker =
        std::thread::spawn(move || worker_run.scope(|| index_limit_disclosures(&worker_index)))
            .join()
            .unwrap_or_else(|_| vec!["worker panicked".to_string()]);
    assert_eq!(from_worker, Vec::<String>::new());

    // The scope is restored after the run, and a fresh run prints again.
    assert!(IndexDisclosureRun::current().is_none());
    assert_eq!(index_limit_disclosures(&inventory_index).len(), 2);
    assert_eq!(
        IndexDisclosureRun::default().scope(|| index_limit_disclosures(&inventory_index)),
        vec![
            include_resolution_disclosure(&inventory_index).unwrap_or_default(),
            module_composition_disclosure(&inventory_index).unwrap_or_default(),
        ]
    );
}

#[test]
fn a_family_absent_from_the_first_index_is_printed_by_a_later_one() {
    // A run admits a family only when an index actually discloses it.
    let clean = RustIndex::default();
    let limited = limited_index(1);
    let (first, second) = IndexDisclosureRun::default().scope(|| {
        (
            index_limit_disclosures(&clean),
            index_limit_disclosures(&limited),
        )
    });
    assert_eq!(first, Vec::<String>::new());
    assert_eq!(second.len(), 2, "{second:?}");
}

#[test]
fn module_composition_disclosure_names_stop_reasons_and_unknown_targets() -> Result<(), String> {
    let no_disclosure = || String::from("module limitations must be disclosed");
    let mut index = RustIndex::default();
    // A file whose composed context chain failed closed (ambiguous
    // ownership), and a declaration whose target is a typed unknown.
    index.insert_file_only(
        PathBuf::from("src/shared.rs"),
        FileFacts {
            role_provenance: crate::analysis::facts::SourceRoleProvenance {
                edges: Vec::new(),
                earliest_unresolved_reason: Some("rust_module_ambiguous_parent".to_string()),
                ..Default::default()
            },
            ..FileFacts::default()
        },
    );
    index.insert_file_only(
        PathBuf::from("src/lib.rs"),
        FileFacts {
            module_declarations: vec![crate::analysis::facts::ModuleDeclarationFact {
                name: "generated".to_string(),
                line: 4,
                path_target: ModulePathTarget::Unknown,
                requires_test: false,
                cfg_guard: None,
                block_level: false,
                block_inline: Vec::new(),
            }],
            ..FileFacts::default()
        },
    );
    // A clean file must not appear.
    index.insert_file_only(PathBuf::from("src/plain.rs"), FileFacts::default());

    let disclosure = module_composition_disclosure(&index).ok_or_else(no_disclosure)?;
    assert!(
        disclosure.contains("2 Rust module composition limitation(s)"),
        "both limitation kinds are counted: {disclosure}"
    );
    assert!(
        disclosure.contains("src/lib.rs:4:rust_module_unresolved_target"),
        "typed-unknown targets are named with their line: {disclosure}"
    );
    assert!(
        disclosure.contains("src/shared.rs:rust_module_ambiguous_parent"),
        "composed-chain stop reasons are named: {disclosure}"
    );
    assert!(!disclosure.contains("src/plain.rs"));
    // #4378: a whole-workspace index names files outside the diff, so the
    // line tells a first-time reader it is not a finding to act on.
    assert!(
        disclosure.contains(
            "affected module contexts remain fail-closed. This is an analysis-limit note about indexed context, not a finding: no action is needed unless evidence you expected from a listed file is missing."
        ),
        "the disclosure closes with one orienting sentence: {disclosure}"
    );

    // An ambiguous parent names a concrete next step.
    assert!(
        disclosure.ends_with(MODULE_AMBIGUOUS_PARENT_NEXT_STEP),
        "ambiguous parents name a next step: {disclosure}"
    );
    // Without an ambiguous parent, no ambiguity next step is printed.
    index.remove_file(Path::new("src/shared.rs"));
    let unresolved_only = module_composition_disclosure(&index).ok_or_else(no_disclosure)?;
    assert!(!unresolved_only.contains("rust_module_ambiguous_parent"));

    // No limitations: no disclosure.
    let clean = RustIndex::default();
    assert_eq!(module_composition_disclosure(&clean), None);

    // Many limited files collapse to the first three plus a remainder,
    // while the count stays the full total.
    let mut many = RustIndex::default();
    for n in 0..6 {
        many.insert_file_only(
            PathBuf::from(format!("src/m{n}.rs")),
            FileFacts {
                role_provenance: crate::analysis::facts::SourceRoleProvenance {
                    edges: Vec::new(),
                    earliest_unresolved_reason: Some("rust_module_ambiguous_parent".to_string()),
                    ..Default::default()
                },
                ..FileFacts::default()
            },
        );
    }
    let collapsed = module_composition_disclosure(&many).ok_or_else(no_disclosure)?;
    assert!(collapsed.contains("6 Rust module composition limitation(s)"));
    assert!(collapsed.contains("src/m2.rs:rust_module_ambiguous_parent, and 3 more;"));
    assert!(!collapsed.contains("src/m3.rs"));
    Ok(())
}
