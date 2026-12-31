#![cfg(not(ripr_lib_test_skip = "analysis::value_resolution"))]
use super::*;
use crate::analysis::seams::{ExpectedSink, RepoSeam, SeamKind};

fn interned(s: &str) -> Arc<str> {
    Arc::from(s)
}

fn interned_pairs<const N: usize>(pairs: [(&str, &str); N]) -> BTreeMap<Arc<str>, Arc<str>> {
    pairs
        .into_iter()
        .map(|(key, value)| (interned(key), interned(value)))
        .collect()
}

fn interned_keys<V>(map: BTreeMap<String, V>) -> BTreeMap<Arc<str>, V> {
    map.into_iter()
        .map(|(key, value)| (interned(&key), value))
        .collect()
}

fn predicate_seam() -> RepoSeam {
    RepoSeam::new(
        "src/pricing.rs",
        "pricing::discounted_total",
        SeamKind::PredicateBoundary,
        0,
        1,
        "amount >= discount_threshold",
        RequiredDiscriminator::BoundaryValue {
            description: "amount >= discount_threshold".to_string(),
        },
        ExpectedSink::ReturnValue,
    )
}

fn invalidation_lines(
    invalidations: &BTreeMap<String, Vec<SourcePosition>>,
    ident: &str,
) -> Vec<usize> {
    invalidations
        .get(ident)
        .into_iter()
        .flatten()
        .map(|position| position.line)
        .collect()
}

#[test]
fn extract_let_bindings_picks_up_literal_rhs_and_skips_expressions() {
    let body = "let a = 100;\nlet b: i32 = 200;\nlet mut c = 300;\nlet d = a + 1;\n";
    let bindings = extract_let_bindings(body);
    assert_eq!(bindings.get("a").map(String::as_str), Some("100"));
    assert_eq!(bindings.get("b").map(String::as_str), Some("200"));
    assert_eq!(bindings.get("c").map(String::as_str), Some("300"));
    assert!(!bindings.contains_key("d"), "non-literal RHS must not bind");
}

#[test]
fn extract_let_bindings_reads_radix_integer_literals() {
    let body = "let h = 0xff;\nlet d = 255;\nlet o = 0o377;\nlet b = 0b1111_1111;\nlet s = 0xff_u64;\nlet x = 0XFF;\n";
    let bindings = extract_owner_call_let_bindings(body);
    assert_eq!(bindings.get("h").map(String::as_str), Some("0xff"));
    assert_eq!(bindings.get("d").map(String::as_str), Some("255"));
    assert_eq!(bindings.get("o").map(String::as_str), Some("0o377"));
    assert_eq!(bindings.get("b").map(String::as_str), Some("0b1111_1111"));
    assert_eq!(bindings.get("s").map(String::as_str), Some("0xff_u64"));
    assert_eq!(bindings.get("x").map(String::as_str), Some("0XFF"));
    assert!(integer_literals_equal("255", "0xff"));
    assert!(!integer_literals_equal("254", "0xff"));
}

#[test]
fn parse_rust_integer_literal_reads_un_underscored_suffixes() {
    assert_eq!(parse_rust_integer_literal("255u64"), None);
    assert_eq!(parse_rust_integer_literal("0xffu8"), None);
    assert_eq!(
        parse_rust_integer_literal_for_let_binding("255u64"),
        Some(255)
    );
    assert_eq!(
        parse_rust_integer_literal_for_let_binding("0xffu8"),
        Some(255)
    );
    assert_eq!(parse_rust_integer_literal_for_let_binding("1i32"), Some(1));
    let body = "let n = 255u64;\nlet m = 0xffu8;\n";
    let owner_bindings = extract_owner_call_let_bindings(body);
    assert_eq!(owner_bindings.get("n").map(String::as_str), Some("255u64"));
    assert_eq!(owner_bindings.get("m").map(String::as_str), Some("0xffu8"));
    let bindings = extract_let_bindings(body);
    assert!(!bindings.contains_key("n"));
    assert!(!bindings.contains_key("m"));
}

#[test]
fn parse_rust_integer_literal_rejects_invalid_spellings() {
    for invalid in ["_1", "_0xff", "0_xff"] {
        assert!(
            parse_rust_integer_literal(invalid).is_none(),
            "{invalid} must not parse"
        );
        assert!(!is_rust_integer_literal(invalid));
    }
}

#[test]
fn extract_struct_field_bindings_picks_up_literal_fields_only() -> Result<(), String> {
    let body = "let case = DiscountCase { amount: 100, threshold: 100, \
                    computed: make_amount() };\n";
    let (bindings, invalidations) = extract_struct_field_bindings(body, 1, &[]);
    let binding = bindings
        .get("case")
        .ok_or_else(|| "same-test struct literal should be indexed".to_string())?;
    let fields = &binding.fields;

    assert_eq!(
        fields.get("amount").map(|value| value.as_ref()),
        Some("100")
    );
    assert_eq!(
        fields.get("threshold").map(|value| value.as_ref()),
        Some("100")
    );
    assert!(
        !fields.contains_key("computed"),
        "non-literal struct fields must stay unresolved"
    );
    assert!(
        !invalidations.contains_key("case"),
        "literal-only struct binding should not be invalidated"
    );
    Ok(())
}

#[test]
fn extract_struct_field_bindings_records_shadow_or_mutation_lines() {
    let shadowed = "let case = DiscountCase { amount: 100 };\nlet case = make_discount_case();\n";
    let (bindings, invalidations) = extract_struct_field_bindings(shadowed, 1, &[]);
    assert!(
        bindings.contains_key("case"),
        "literal binding remains available for calls before the shadow"
    );
    assert_eq!(invalidation_lines(&invalidations, "case"), vec![2]);

    let mutated = "let case = DiscountCase { amount: 100 };\ncase.amount = make_amount();\n";
    let (bindings, invalidations) = extract_struct_field_bindings(mutated, 1, &[]);
    assert!(
        bindings.contains_key("case"),
        "literal binding remains available for calls before mutation"
    );
    assert_eq!(invalidation_lines(&invalidations, "case"), vec![2]);

    let mutable = "let mut case = DiscountCase { amount: 100 };\n";
    let (bindings, invalidations) = extract_struct_field_bindings(mutable, 1, &[]);
    assert!(
        !bindings.contains_key("case"),
        "mutable fixture bindings must stay unresolved"
    );
    assert_eq!(invalidation_lines(&invalidations, "case"), vec![1]);
}

#[test]
fn extract_struct_field_bindings_records_test_function_parameter_invalidations() {
    let body = "fn via_param(case: DiscountCase) { \
                        discounted_total(case.amount, case.threshold); \
                        let case = DiscountCase { amount: 100, threshold: 100 }; \
                    }\n";
    let param_names = extract_fn_param_names(body);
    let (_bindings, invalidations) = extract_struct_field_bindings(body, 1, &param_names);

    assert!(
        invalidation_lines(&invalidations, "case").contains(&1),
        "fixture parameter names must invalidate same-name projection resolution"
    );
}

#[test]
fn extract_struct_field_bindings_records_common_non_let_shadowing_lines() {
    for (body, ident) in [
        (
            "let case = DiscountCase { amount: 100 };\n\
                 for case in helper_cases() { discounted_total(case.amount, 100); }\n",
            "case",
        ),
        (
            "let q = Quote { amount: 100 };\n\
                 for q in helper_cases() { discounted_total(q.amount, 100); }\n",
            "q",
        ),
        (
            "let case = DiscountCase { amount: 100 };\n\
                 if let Some(case) = make_case() { discounted_total(case.amount, 100); }\n",
            "case",
        ),
        (
            "let case = DiscountCase { amount: 100 };\n\
                 cases.iter().for_each(|case| discounted_total(case.amount, 100));\n",
            "case",
        ),
        (
            "let case = DiscountCase { amount: 100 };\n\
                 match make_case() { Some(case) => discounted_total(case.amount, 100), _ => 0 };\n",
            "case",
        ),
    ] {
        let (bindings, invalidations) = extract_struct_field_bindings(body, 1, &[]);
        assert!(
            bindings.contains_key(ident),
            "literal binding remains available for calls before non-let shadowing: {body}"
        );
        assert!(
            invalidation_lines(&invalidations, ident)
                .iter()
                .any(|line| *line >= 2),
            "non-let shadowing binders must invalidate projection values at their line: {body}"
        );
    }
}

#[test]
fn extract_struct_field_bindings_records_non_simple_let_pattern_shadowing_lines() {
    for body in [
        "let case = DiscountCase { amount: 100 };\n\
             let Some(case) = make_case() else { return; };\n\
             discounted_total(case.amount, 100);\n",
        "let case = DiscountCase { amount: 100 };\n\
             let (case, _) = helper_case();\n\
             discounted_total(case.amount, 100);\n",
    ] {
        let (bindings, invalidations) = extract_struct_field_bindings(body, 1, &[]);
        assert!(
            bindings.contains_key("case"),
            "literal binding remains available for calls before let-pattern shadowing: {body}"
        );
        assert!(
            invalidation_lines(&invalidations, "case").contains(&2),
            "non-simple let pattern binders must invalidate projection values at their line: {body}"
        );
    }
}

#[test]
fn resolve_same_test_struct_field_projection() {
    let seam = predicate_seam();
    let (struct_field_bindings, struct_field_invalidations) = extract_struct_field_bindings(
        "let case = DiscountCase { amount: 100, discount_threshold: 100 };\n",
        1,
        &[],
    );
    let facts = ValueEnvFacts {
        struct_field_bindings: interned_keys(struct_field_bindings),
        struct_field_invalidations: interned_keys(struct_field_invalidations),
        ..ValueEnvFacts::default()
    };
    let env = ValueEnv::new(&seam, &facts);

    assert_eq!(
        env.resolve("case.amount"),
        vec![("100".to_string(), ValueContext::FunctionArgument)]
    );
    assert!(
        env.resolve("make_case().amount").is_empty(),
        "helper-built fixture projections must remain opaque"
    );
}

#[test]
fn resolve_shared_borrowed_identifier_once() {
    let seam = predicate_seam();
    let facts = ValueEnvFacts {
        let_bindings: interned_pairs([("amount", "100")]),
        ..ValueEnvFacts::default()
    };
    let env = ValueEnv::new(&seam, &facts);

    assert_eq!(
        env.resolve("&amount"),
        vec![("100".to_string(), ValueContext::FunctionArgument)]
    );
    assert!(
        env.resolve("&mut amount").is_empty(),
        "mutable borrows stay opaque until mutation ordering is tracked"
    );
    assert!(
        env.resolve("&make_amount()").is_empty(),
        "borrowed helper expressions must not invent activation values"
    );
}

#[test]
fn resolve_same_test_struct_field_projection_is_source_order_scoped() {
    let seam = predicate_seam();
    let body = "let case = DiscountCase { amount: 100, discount_threshold: 100 };\n\
                    discounted_total(case.amount, case.discount_threshold);\n\
                    let case = make_discount_case();\n";
    let (struct_field_bindings, struct_field_invalidations) =
        extract_struct_field_bindings(body, 10, &[]);
    let facts = ValueEnvFacts {
        struct_field_bindings: interned_keys(struct_field_bindings),
        struct_field_invalidations: interned_keys(struct_field_invalidations),
        ..ValueEnvFacts::default()
    };
    let env = ValueEnv::new(&seam, &facts);

    assert_eq!(
        env.resolve_at("case.amount", 11),
        vec![("100".to_string(), ValueContext::FunctionArgument)],
        "later shadowing must not erase values for an earlier owner call"
    );
    assert!(
        env.resolve_at("case.amount", 12).is_empty(),
        "projection values must stay unresolved once the shadowing line is reached"
    );
}

#[test]
fn resolve_same_test_struct_field_projection_requires_value_visible_at_call() {
    let seam = predicate_seam();
    let body = "discounted_total(case.amount, case.discount_threshold);\n\
                    let case = DiscountCase { amount: 100, discount_threshold: 100 };\n";
    let (struct_field_bindings, struct_field_invalidations) =
        extract_struct_field_bindings(body, 10, &[]);
    let facts = ValueEnvFacts {
        struct_field_bindings: interned_keys(struct_field_bindings),
        struct_field_invalidations: interned_keys(struct_field_invalidations),
        ..ValueEnvFacts::default()
    };
    let env = ValueEnv::new(&seam, &facts);

    assert!(
        env.resolve_at("case.amount", 10).is_empty(),
        "later literals must not explain owner-call projections before the binding"
    );
    assert_eq!(
        env.resolve_at("case.amount", 11),
        vec![("100".to_string(), ValueContext::FunctionArgument)],
        "the literal becomes available only once the binding line is reached"
    );
}

#[test]
fn resolve_same_test_struct_field_projection_is_column_scoped_on_same_line() {
    let seam = predicate_seam();
    let late_body = "discounted_total(case.amount, case.discount_threshold); \
                         let case = DiscountCase { amount: 100, discount_threshold: 100 };\n";
    let (struct_field_bindings, struct_field_invalidations) =
        extract_struct_field_bindings(late_body, 10, &[]);
    let facts = ValueEnvFacts {
        struct_field_bindings: interned_keys(struct_field_bindings),
        struct_field_invalidations: interned_keys(struct_field_invalidations),
        ..ValueEnvFacts::default()
    };
    let env = ValueEnv::new(&seam, &facts);
    assert!(
        env.resolve_at_call("case.amount", 10, "discounted_total", late_body.trim())
            .is_empty(),
        "same-line literals after the owner call must not explain earlier field projections"
    );

    let visible_body = "let case = DiscountCase { amount: 100, discount_threshold: 100 }; \
                            discounted_total(case.amount, case.discount_threshold);\n";
    let (struct_field_bindings, struct_field_invalidations) =
        extract_struct_field_bindings(visible_body, 10, &[]);
    let facts = ValueEnvFacts {
        struct_field_bindings: interned_keys(struct_field_bindings),
        struct_field_invalidations: interned_keys(struct_field_invalidations),
        ..ValueEnvFacts::default()
    };
    let env = ValueEnv::new(&seam, &facts);
    assert_eq!(
        env.resolve_at_call("case.amount", 10, "discounted_total", visible_body.trim()),
        vec![("100".to_string(), ValueContext::FunctionArgument)],
        "same-line literals before the owner call remain safe activation values"
    );
}

#[test]
fn resolve_same_test_struct_field_projection_is_mutation_scoped() {
    let seam = predicate_seam();
    let body = "let case = DiscountCase { amount: 100, discount_threshold: 100 };\n\
                    discounted_total(case.amount, case.discount_threshold);\n\
                    case.amount = make_amount();\n";
    let (struct_field_bindings, struct_field_invalidations) =
        extract_struct_field_bindings(body, 10, &[]);
    let facts = ValueEnvFacts {
        struct_field_bindings: interned_keys(struct_field_bindings),
        struct_field_invalidations: interned_keys(struct_field_invalidations),
        ..ValueEnvFacts::default()
    };
    let env = ValueEnv::new(&seam, &facts);

    assert_eq!(
        env.resolve_at("case.amount", 11),
        vec![("100".to_string(), ValueContext::FunctionArgument)],
        "later mutation must not erase values for an earlier owner call"
    );
    assert!(
        env.resolve_at("case.amount", 12).is_empty(),
        "projection values must stay unresolved once the mutation line is reached"
    );
}

#[test]
fn resolve_at_ignores_empty_arguments() {
    let seam = predicate_seam();
    let facts = ValueEnvFacts::default();
    let env = ValueEnv::new(&seam, &facts);

    assert!(
        env.resolve_at("   ", 1).is_empty(),
        "empty argument text must not produce activation values"
    );
}

#[test]
fn resolve_at_unwraps_literal_path_constructors_only() {
    let seam = predicate_seam();
    let facts = ValueEnvFacts {
        bare_std_path_imported: true,
        bare_std_path_buf_imported: true,
        ..ValueEnvFacts::default()
    };
    let env = ValueEnv::new(&seam, &facts);

    assert_eq!(
        env.resolve_at(r#"Path::new("target/ripr/workflow")"#, 1),
        vec![(
            r#""target/ripr/workflow""#.to_string(),
            ValueContext::FunctionArgument
        )],
        "Path::new string literals should become concrete activation values"
    );
    assert_eq!(
        env.resolve_at(r#"PathBuf::from("target/ripr/workflow")"#, 1),
        vec![(
            r#""target/ripr/workflow""#.to_string(),
            ValueContext::FunctionArgument
        )],
        "imported PathBuf::from string literals should become concrete activation values"
    );
    assert_eq!(
        env.resolve_at(r#"std::path::Path::new(".")"#, 1),
        vec![(r#"".""#.to_string(), ValueContext::FunctionArgument)],
        "fully qualified Path::new literals should become concrete activation values"
    );
    assert_eq!(
        env.resolve_at(r#"::std::path::Path::new(".")"#, 1),
        vec![(r#"".""#.to_string(), ValueContext::FunctionArgument)],
        "root-qualified Path::new literals should become concrete activation values"
    );
    assert_eq!(
        env.resolve_at(r#"std::path::PathBuf::from(".")"#, 1),
        vec![(r#"".""#.to_string(), ValueContext::FunctionArgument)],
        "PathBuf::from string literals should become concrete activation values"
    );
    assert_eq!(
        env.resolve_at(r#"::std::path::PathBuf::from(".")"#, 1),
        vec![(r#"".""#.to_string(), ValueContext::FunctionArgument)],
        "root-qualified PathBuf::from literals should become concrete activation values"
    );
    assert!(
        env.resolve_at("Path::new(out_dir)", 1).is_empty(),
        "non-literal path constructors must remain unresolved"
    );
}

#[test]
fn resolve_at_requires_std_import_for_bare_path_constructors() {
    let seam = predicate_seam();
    let facts = ValueEnvFacts::default();
    let env = ValueEnv::new(&seam, &facts);

    assert!(
        env.resolve_at(r#"Path::new("target/ripr/workflow")"#, 1)
            .is_empty(),
        "bare Path::new must stay unresolved without same-file std import evidence"
    );
    assert!(
        env.resolve_at(r#"PathBuf::from("target/ripr/workflow")"#, 1)
            .is_empty(),
        "bare PathBuf::from must stay unresolved without same-file std import evidence"
    );
    assert_eq!(
        env.resolve_at(r#"std::path::Path::new("target/ripr/workflow")"#, 1),
        vec![(
            r#""target/ripr/workflow""#.to_string(),
            ValueContext::FunctionArgument
        )],
        "fully qualified std path constructors do not need bare import evidence"
    );
}

#[test]
fn extract_path_constructor_imports_excludes_same_file_shadows() {
    let imports = extract_path_constructor_imports(
        r#"
use std::path::{Path, PathBuf};
fn uses_path(path: &Path) {}
"#,
    );
    assert!(imports.path, "brace import should enable bare Path::new");
    assert!(
        imports.path_buf,
        "brace import should enable bare PathBuf::from"
    );

    let alias = extract_path_constructor_imports("use std::path::Path as StdPath;\n");
    assert!(
        !alias.path,
        "aliased std Path import must not enable bare Path::new"
    );

    let shadow = extract_path_constructor_imports(
        r#"
use std::path::Path;
struct Path;
"#,
    );
    assert!(
        !shadow.path,
        "same-file Path shadow must keep bare Path::new unresolved"
    );

    let visible_shadow = extract_path_constructor_imports(
        r#"
use std::path::PathBuf;
pub(super) struct PathBuf;
"#,
    );
    assert!(
        !visible_shadow.path_buf,
        "same-file visible PathBuf shadow must keep bare PathBuf::from unresolved"
    );
}

#[test]
fn extract_module_constants_finds_const_and_static_top_level() {
    let source = "pub const A: i32 = 1;\nstatic B: i32 = 2;\n\
                      pub(crate) const C: i32 = 3;\n";
    let consts = extract_module_constants(source);
    assert_eq!(consts.get("A").map(String::as_str), Some("1"));
    assert_eq!(consts.get("B").map(String::as_str), Some("2"));
    assert_eq!(consts.get("C").map(String::as_str), Some("3"));
}

#[test]
fn looks_like_literal_accepts_numbers_strings_bools_paths_and_rejects_others() {
    for ok in [
        "100",
        "-5",
        "1_000",
        "1.5",
        "\"hi\"",
        "true",
        "false",
        "None",
        "Color::Red",
        "MyError::ParseError",
    ] {
        assert!(looks_like_literal(ok), "{ok} should look like a literal");
    }
    for bad in ["amount", "make_quote()", "x + 1"] {
        assert!(
            !looks_like_literal(bad),
            "{bad} must not look like a literal"
        );
    }
}

#[test]
fn unwrap_option_or_result_peels_one_level_only() {
    assert_eq!(unwrap_option_or_result("Some(100)").as_deref(), Some("100"));
    assert_eq!(unwrap_option_or_result("Ok(42)").as_deref(), Some("42"));
    assert_eq!(
        unwrap_option_or_result("Err(MyError::A)").as_deref(),
        Some("MyError::A")
    );
    assert_eq!(unwrap_option_or_result("100"), None);
}

#[test]
fn resolve_option_result_constructor_keeps_unresolved_inner_opaque() {
    let seam = predicate_seam();
    let facts = ValueEnvFacts::default();
    let env = ValueEnv::new(&seam, &facts);
    assert!(
        env.resolve("Some(make_amount())").is_empty(),
        "opaque constructor payloads must not become observed values"
    );
}

#[test]
fn extract_rstest_cases_preserves_string_literal_whitespace() {
    let test = TestSummary {
        name: "t".to_string(),
        file: std::path::PathBuf::from("tests/x.rs"),
        start_line: 1,
        end_line: 1,
        body: "fn t(input: &str) { check(input); }".into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: vec!["#[rstest]".to_string(), "#[case(\"a b\")]".to_string()].into(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    };
    let (cases, params) = extract_rstest_cases(&test);
    assert_eq!(params, vec!["input"]);
    assert_eq!(cases, vec![vec!["\"a b\"".to_string()]]);
}

#[test]
fn strip_comments_and_strings_removes_line_comments_and_string_contents() {
    let input = "let x = 1; // let x = 999;\nlet s = \"shadow = 0\";\n";
    let cleaned = strip_comments_and_strings(input);
    assert!(
        !cleaned.contains("999"),
        "comment-shadowed value must be stripped"
    );
    assert!(
        !cleaned.contains("shadow = 0"),
        "string-shadowed value must be stripped"
    );
}

#[test]
fn scan_for_table_loops_extracts_named_columns() {
    let body = "for (a, b, c) in [(1, 2, 3), (4, 5, 6)] { let _ = (a, b, c); }\n";
    let captures = scan_for_table_loops(body);
    assert_eq!(captures.len(), 1);
    let cap = &captures[0];
    assert_eq!(cap.idents.len(), 3);
    assert_eq!(cap.rows.len(), 2);
    assert_eq!(cap.rows[0], vec!["1", "2", "3"]);
    assert_eq!(cap.rows[1], vec!["4", "5", "6"]);
}

#[test]
fn scan_builder_calls_finds_method_chain_arguments() {
    let body = "let q = Quote::new().amount(100).threshold(200).build();\n";
    let calls = scan_builder_calls(body);
    let methods: Vec<&str> = calls.iter().map(|c| c.method.as_str()).collect();
    assert!(methods.contains(&"amount"));
    assert!(methods.contains(&"threshold"));
    assert!(methods.contains(&"build"));
}

#[test]
fn builder_method_match_accepts_fixture_override_prefixes_and_rejects_unrelated_methods() {
    let allowed: std::collections::BTreeSet<String> = ["amount", "threshold"]
        .into_iter()
        .map(str::to_string)
        .collect();
    assert!(builder_method_matches_allowed("amount", &allowed));
    assert!(builder_method_matches_allowed("with_amount", &allowed));
    assert!(builder_method_matches_allowed("set_threshold", &allowed));
    assert!(builder_method_matches_allowed("amount_cents", &allowed));
    assert!(!builder_method_matches_allowed("with_seed", &allowed));
    assert!(!builder_method_matches_allowed("discount", &allowed));
}

#[test]
fn allowed_builder_method_names_includes_required_discriminator_tokens() {
    // Build a minimal env; we only need the seam for this assertion.
    let seam = predicate_seam();
    let test = TestSummary {
        name: "t".to_string(),
        file: std::path::PathBuf::from("tests/x.rs"),
        start_line: 1,
        end_line: 1,
        body: String::new().into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    };
    let facts = ValueEnvFacts::default();
    let env = ValueEnv::new(&seam, &facts);
    // Suppress dead-code warnings by referencing the param.
    let _ = &test;
    let allowed = env.allowed_builder_method_names();
    assert!(allowed.contains("amount"));
    assert!(allowed.contains("discount_threshold"));
}

#[test]
fn builder_facts_skips_bodies_that_name_no_allowed_token_and_matches_the_full_scan() {
    let seam = predicate_seam();
    let facts = ValueEnvFacts::default();
    let env = ValueEnv::new(&seam, &facts);
    let allowed = env.allowed_builder_method_names();
    // The reference keeps every step the prefilter skips.
    let full_scan = |body: &str| -> Vec<(usize, String, String)> {
        scan_builder_calls(&strip_comments_and_strings(body))
            .into_iter()
            .filter(|cap| builder_method_matches_allowed(&cap.method, &allowed))
            .flat_map(|cap| {
                extract_inner_literals(&cap.arg)
                    .into_iter()
                    .map(move |value| (cap.line, cap.method.clone(), value))
            })
            .collect()
    };
    let bodies = [
        "let q = Quote::new().amount(100).threshold(200).build();\n",
        "let q = Quote::new().with_amount(7).set_discount_threshold(9);\n",
        "let q = Quote::new().seed(3).build();\n",
        "let q = Quote::new(); // .amount(100) in a comment\n",
        "let q = Quote::new().label(\".amount(100)\");\n",
        "let q = Quote::new()\n    .amount(1)\n    .other(2);\n",
        "",
    ];
    for body in bodies {
        let got: Vec<(usize, String, String)> = env
            .builder_facts(body)
            .into_iter()
            .map(|fact| {
                let method = fact
                    .text
                    .trim_start_matches('.')
                    .split('(')
                    .next()
                    .unwrap_or_default()
                    .to_string();
                (fact.line, method, fact.value)
            })
            .collect();
        assert_eq!(
            got,
            full_scan(body),
            "prefilter changed the result for {body:?}"
        );
    }
    assert!(
        !env.builder_facts("let q = Quote::new().amount(100);\n")
            .is_empty(),
        "a body that names an allowed token still yields its builder fact"
    );
    assert!(
        env.builder_facts("let q = Quote::new().seed(3);\n")
            .is_empty(),
        "a body that names no allowed token yields nothing"
    );
}

#[test]
fn field_assignment_named_constant_values_are_exact_and_bounded() -> Result<(), String> {
    let constants = interned_pairs([("SUPPORTED_VERSION", "1")]);
    for (expression, expected) in [
        ("SUPPORTED_VERSION", vec!["SUPPORTED_VERSION".to_string()]),
        ("SUPPORTED_VERSION - 1", vec!["0".to_string()]),
        ("SUPPORTED_VERSION + 1", vec!["2".to_string()]),
    ] {
        let actual = resolve_field_assignment_values(expression, &constants);
        if actual != expected {
            return Err(format!(
                "unexpected field-assignment resolution for {expression}: {actual:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn field_assignment_values_fail_closed_for_unresolved_or_ambiguous_expressions()
-> Result<(), String> {
    let constants = interned_pairs([("SUPPORTED_VERSION", "1"), ("SUPPORTED_VERSION_COPY", "1")]);
    if resolve_field_assignment_values("SUPPORTED_VERSION_COPY", &constants)
        != vec!["SUPPORTED_VERSION_COPY".to_string()]
    {
        return Err("similarly named constants must preserve their exact identity".to_string());
    }
    for expression in [
        "UNDECLARED_VERSION",
        "supported_version()",
        "SUPPORTED_VERSION + offset",
        "SUPPORTED_VERSION * 2",
    ] {
        if !resolve_field_assignment_values(expression, &constants).is_empty() {
            return Err(format!(
                "unsupported field-assignment expression must stay unresolved: {expression}"
            ));
        }
    }
    Ok(())
}

#[test]
fn field_assignment_control_flow_and_mutable_alias_guards_are_conservative() -> Result<(), String> {
    let body = r#"fn test() {
        file.body_model_version = SUPPORTED_VERSION;
        if runtime_flag() {
            file.body_model_version = SUPPORTED_VERSION;
        }
        mutate(&mut file);
        mutate(& mut file);
        mutate(&mut filename);
    }"#;
    let first = body
        .find("file.body_model_version")
        .ok_or_else(|| "top-level field assignment fixture must exist".to_string())?;
    let nested = body
        .rfind("file.body_model_version")
        .ok_or_else(|| "nested field assignment fixture must exist".to_string())?;
    if !is_unconditional_test_statement(body, first) {
        return Err("function-body field assignment must remain eligible".to_string());
    }
    if is_unconditional_test_statement(body, nested) {
        return Err("control-flow-nested field assignment must fail closed".to_string());
    }
    let borrow_positions = mutable_borrow_positions(body, 10);
    let borrows = borrow_positions.get("file").cloned().unwrap_or_default();
    if borrows.len() != 2 {
        return Err(format!(
            "exact mutable-borrow scan must accept whitespace and reject prefix matches: {borrows:?}"
        ));
    }
    if borrow_positions.get("filename").map(Vec::len) != Some(1) {
        return Err(format!(
            "similarly prefixed mutable borrow must retain distinct identity: {borrow_positions:?}"
        ));
    }
    Ok(())
}

#[test]
fn mutable_borrow_before_assignment_does_not_invalidate_the_later_value() -> Result<(), String> {
    let mut facts = ValueEnvFacts::default();
    facts.local_binding_positions.insert(
        interned("file"),
        vec![SourcePosition { line: 1, column: 0 }],
    );
    facts.field_assignment_invalidations.insert(
        interned("file"),
        vec![SourcePosition { line: 2, column: 0 }],
    );
    facts
        .field_assignments
        .entry(interned("file"))
        .or_default()
        .insert(
            interned("body_model_version"),
            vec![FieldAssignmentBinding {
                position: SourcePosition { line: 3, column: 0 },
                values: vec![interned("SUPPORTED_VERSION")],
            }],
        );
    let seam = predicate_seam();
    let env = ValueEnv::new(&seam, &facts);
    let actual = env.resolve_at("file.body_model_version", 4);
    let expected = vec![(
        "SUPPORTED_VERSION".to_string(),
        ValueContext::FunctionArgument,
    )];
    if actual != expected {
        return Err(format!(
            "a mutation before the selected assignment must not invalidate its value: {actual:?}"
        ));
    }
    Ok(())
}

#[test]
fn invalidated_field_assignment_does_not_fall_back_to_a_stale_struct_value() -> Result<(), String> {
    let mut facts = ValueEnvFacts::default();
    facts.local_binding_positions.insert(
        interned("file"),
        vec![SourcePosition { line: 1, column: 0 }],
    );
    facts.struct_field_bindings.insert(
        interned("file"),
        StructFieldBinding {
            position: SourcePosition { line: 1, column: 0 },
            fields: interned_pairs([("body_model_version", "0")]),
        },
    );
    facts
        .field_assignments
        .entry(interned("file"))
        .or_default()
        .insert(
            interned("body_model_version"),
            vec![FieldAssignmentBinding {
                position: SourcePosition { line: 2, column: 0 },
                values: vec![interned("SUPPORTED_VERSION")],
            }],
        );
    facts.field_assignment_invalidations.insert(
        interned("file"),
        vec![SourcePosition { line: 3, column: 0 }],
    );
    let seam = predicate_seam();
    let env = ValueEnv::new(&seam, &facts);
    let actual = env.resolve_at("file.body_model_version", 4);
    if !actual.is_empty() {
        return Err(format!(
            "an invalidated field assignment must block stale struct fallback: {actual:?}"
        ));
    }
    Ok(())
}

#[test]
fn named_constant_reads_one_same_file_integer_declaration() {
    let source = "//! pricing\npub const DISCOUNT_THRESHOLD: u64 = 10_000;\npub(crate) const LIMIT: i32 = -5;\nconst fn helper() -> u64 { 1 }\n";
    assert_eq!(
        named_constant(source, "DISCOUNT_THRESHOLD"),
        NamedConstant::Value("10_000".to_string())
    );
    assert_eq!(
        named_constant(source, "LIMIT"),
        NamedConstant::Value("-5".to_string())
    );
    assert_eq!(named_constant(source, "OTHER"), NamedConstant::Undeclared);
}

#[test]
fn named_constant_fails_closed_on_computed_duplicate_or_mutable_declarations() {
    let computed = "pub const DISCOUNT_THRESHOLD: u64 = 10 * 1_000;\n";
    assert_eq!(
        named_constant(computed, "DISCOUNT_THRESHOLD"),
        NamedConstant::Opaque
    );
    let suffixed = "pub const DISCOUNT_THRESHOLD: u64 = 10_000u64;\n";
    assert_eq!(
        named_constant(suffixed, "DISCOUNT_THRESHOLD"),
        NamedConstant::Opaque
    );
    let duplicated = "mod eu {\n    pub const LIMIT: u32 = 10;\n}\nmod us {\n    pub const LIMIT: u32 = 20;\n}\n";
    assert_eq!(
        named_constant(duplicated, "LIMIT"),
        NamedConstant::Ambiguous
    );
    let mutable = "static mut LIMIT: u32 = 10;\n";
    assert_eq!(named_constant(mutable, "LIMIT"), NamedConstant::Opaque);
    let commented = "// const LIMIT: u32 = 10;\n";
    assert_eq!(
        named_constant(commented, "LIMIT"),
        NamedConstant::Undeclared
    );
}

#[test]
fn constant_operand_names_and_arguments_match_by_identity() {
    assert_eq!(
        constant_operand_name(" DISCOUNT_THRESHOLD "),
        Some("DISCOUNT_THRESHOLD")
    );
    assert_eq!(constant_operand_name("Self::LIMIT"), Some("LIMIT"));
    assert_eq!(constant_operand_name("threshold"), None);
    assert_eq!(constant_operand_name("config.limit"), None);
    assert_eq!(constant_operand_name("10_000"), None);

    assert!(argument_names_constant(
        "DISCOUNT_THRESHOLD",
        "DISCOUNT_THRESHOLD"
    ));
    assert!(argument_names_constant(
        "&DISCOUNT_THRESHOLD",
        "DISCOUNT_THRESHOLD"
    ));
    assert!(argument_names_constant(
        "pricing::DISCOUNT_THRESHOLD",
        "DISCOUNT_THRESHOLD"
    ));
    assert!(!argument_names_constant(
        "DISCOUNT_THRESHOLD + 1",
        "DISCOUNT_THRESHOLD"
    ));
    assert!(!argument_names_constant(
        "OTHER_DISCOUNT_THRESHOLD",
        "DISCOUNT_THRESHOLD"
    ));
    assert!(!argument_names_constant("10_000", "DISCOUNT_THRESHOLD"));
}

#[test]
fn named_constant_counts_attribute_prefixed_declarations() {
    let attributed = "#[doc(hidden)] pub const LIMIT: u32 = 10;\n";
    assert!(named_constant(attributed, "LIMIT").is_declared_once());
    let cfg_pair = "#[cfg(feature = \"eu\")] const LIMIT: u32 = 10;\n#[cfg(not(feature = \"eu\"))]\nconst LIMIT: u32 = 20;\n";
    assert_eq!(named_constant(cfg_pair, "LIMIT"), NamedConstant::Ambiguous);
    let nested_brackets =
        "#[doc = \"[x]\"] #[doc(hidden)] const LIMIT: u32 = 10;\nconst LIMIT: u32 = 20;\n";
    assert_eq!(
        named_constant(nested_brackets, "LIMIT"),
        NamedConstant::Ambiguous
    );
}

#[test]
fn a_test_file_declaring_the_same_constant_name_may_shadow_the_owner() {
    let owner = std::path::Path::new("src/pricing.rs");
    let test = std::path::Path::new("tests/pricing.rs");
    let shadowing = "const DISCOUNT_THRESHOLD: u64 = 5;\n#[test]\nfn t() {}\n";
    let importing = "use app::pricing::DISCOUNT_THRESHOLD;\n#[test]\nfn t() {}\n";
    assert!(test_file_may_shadow_constant(
        owner,
        test,
        Some(shadowing),
        "DISCOUNT_THRESHOLD"
    ));
    assert!(!test_file_may_shadow_constant(
        owner,
        test,
        Some(importing),
        "DISCOUNT_THRESHOLD"
    ));
    // Source not available: fail closed.
    assert!(test_file_may_shadow_constant(
        owner,
        test,
        None,
        "DISCOUNT_THRESHOLD"
    ));
    // Same file as the owner: the owner lookup already counts a second
    // declaration as ambiguous.
    assert!(!test_file_may_shadow_constant(
        owner,
        owner,
        Some(shadowing),
        "DISCOUNT_THRESHOLD"
    ));
}

#[test]
fn extract_rstest_cases_maps_case_rows_to_case_marked_parameters_only() {
    // Real rstest marks case parameters `#[case]`; unmarked parameters are
    // fixtures and take no case column.
    let test = TestSummary {
        name: "t".to_string(),
        file: std::path::PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: 1,
        body: "fn t(fixture: Db, #[case] x: u32, #[values(vec![1])] v: Vec<u8>, #[case] mut expected: bool) { assert_eq!(gate(x), expected); }".into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: vec![
            "#[rstest]".to_string(),
            "#[case(10, false)]".to_string(),
            "#[case(11, true)]".to_string(),
        ].into(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    };

    let (cases, params) = extract_rstest_cases(&test);

    assert_eq!(params, vec!["x", "expected"]);
    assert_eq!(
        cases,
        vec![
            vec!["10".to_string(), "false".to_string()],
            vec!["11".to_string(), "true".to_string()],
        ]
    );
    assert_eq!(
        extract_fn_param_names(&test.body),
        vec!["fixture", "x", "v", "expected"],
        "every parameter still counts for shadow invalidation"
    );
}

#[test]
fn extract_rstest_cases_reads_named_case_rows() {
    // rstest's `#[case::description(..)]` form carries the same positional
    // row as `#[case(..)]`; only the generated test name differs.
    let test = TestSummary {
        name: "t".to_string(),
        file: std::path::PathBuf::from("tests/t.rs"),
        start_line: 1,
        end_line: 1,
        body: "fn t(#[case] amount: u32, #[case] expected: u32) { assert_eq!(discount(amount), expected); }".into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: vec![
            "#[rstest]".to_string(),
            "#[case::below(50, 0)]".to_string(),
            "#[case(100, 0)]".to_string(),
            "#[case::r#above (200, 20)]".to_string(),
            "#[case :: égal(100, 0)]".to_string(),
            "#[case::two::parts(7, 7)]".to_string(),
            "#[cases(9, 9)]".to_string(),
        ]
        .into(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    };

    let (cases, params) = extract_rstest_cases(&test);

    assert_eq!(params, vec!["amount", "expected"]);
    assert_eq!(
        cases,
        vec![
            vec!["50".to_string(), "0".to_string()],
            vec!["100".to_string(), "0".to_string()],
            vec!["200".to_string(), "20".to_string()],
            vec!["100".to_string(), "0".to_string()],
        ],
        "named rows bind like plain rows; a multi-segment path or another attribute binds nothing"
    );

    // A bare `#[case::name]` carries no row.
    let mut bare = test.clone();
    bare.attrs = vec!["#[rstest]".to_string(), "#[case::name]".to_string()].into();
    assert!(extract_rstest_cases(&bare).0.is_empty());

    // A named rstest row beside `test_case` rows has no single binding rule,
    // so the function binds nothing, as with a plain `#[case(..)]` row.
    let mut mixed = test.clone();
    mixed.attrs = vec![
        "#[test_case(100, 0)]".to_string(),
        "#[case::equal(100, 0)]".to_string(),
    ]
    .into();
    assert_eq!(extract_rstest_cases(&mixed), (Vec::new(), Vec::new()));
}

#[test]
fn case_columns_stay_aligned_past_a_pattern_parameter() {
    // Review of #4715: a `ref` case parameter was dropped from the list, so
    // `amount` took the first column (10, 9) instead of its own (100, 200).
    let test = TestSummary {
        name: "far_above".to_string(),
        file: std::path::PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: 1,
        body:
            "fn far_above(#[case] ref _label: u32, #[case] amount: u32) { assert!(gate(amount)); }"
                .into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: vec![
            "#[rstest]".to_string(),
            "#[case(10, 100)]".to_string(),
            "#[case(9, 200)]".to_string(),
        ]
        .into(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    };

    assert_eq!(
        test_case_bound_literals(&test, "amount"),
        vec!["100", "200"]
    );
}

#[test]
fn case_value_not_credited_past_a_shadowing_let_after_a_url_string() {
    // Review of #4715: `strip_comments_and_strings` cut the line at the
    // `//` inside `"http://example"`, so the shadowing `let amount` after
    // the string vanished from the rebound scan and `gate(amount)` was
    // credited with the original case value. A string-internal `//` is not
    // a comment; the binding after it must fail the case credit closed.
    let test = TestSummary {
        name: "rebound_after_url".to_string(),
        file: std::path::PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: 1,
        body: "fn rebound_after_url(#[case] amount: u32) { let _url = \"http://example\"; let amount = amount + 1; gate(amount); }".into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: vec![
            "#[rstest]".to_string(),
            "#[case(100)]".to_string(),
            "#[case(200)]".to_string(),
        ].into(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    };

    assert_eq!(
        test_case_bound_literals(&test, "amount"),
        Vec::<String>::new()
    );
}

fn rstest_case_test(name: &str, body: &str) -> TestSummary {
    TestSummary {
        name: name.to_string(),
        file: std::path::PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: 1,
        body: body.into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: vec![
            "#[rstest]".to_string(),
            "#[case(100)]".to_string(),
            "#[case(200)]".to_string(),
        ]
        .into(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    }
}

#[test]
fn case_value_not_credited_past_a_shadowing_let_after_a_char_or_raw_string_literal() {
    // Review of #4715: the lexical scanner tracks only `"` strings, so a
    // `'"'` char literal or a raw string with an embedded quote left it
    // "inside a string" and hid the shadowing `let amount` that follows.
    // The parser-backed binding count fails the case credit closed.
    for body in [
        "fn rebound(#[case] amount: u32) { let _c = '\"'; let amount = amount + 1; gate(amount); }",
        "fn rebound(#[case] amount: u32) { let _r = r#\"a\"b\"#; let amount = amount + 1; gate(amount); }",
    ] {
        let test = rstest_case_test("rebound", body);
        assert_eq!(
            test_case_bound_literals(&test, "amount"),
            Vec::<String>::new(),
            "`{body}` must not credit the original case values"
        );
    }
}

#[test]
fn case_value_credited_past_a_char_or_raw_string_literal_without_rebinding() {
    // Positive control for the test above: the same literals with no
    // shadowing binding still credit every case row.
    for body in [
        "fn kept(#[case] amount: u32) { let _c = '\"'; gate(amount); }",
        "fn kept(#[case] amount: u32) { let _r = r#\"a\"b\"#; gate(amount); }",
    ] {
        let test = rstest_case_test("kept", body);
        assert_eq!(
            test_case_bound_literals(&test, "amount"),
            vec!["100".to_string(), "200".to_string()],
            "`{body}` should credit the case values"
        );
    }
}

#[test]
fn case_value_not_credited_when_the_test_body_does_not_parse() {
    let test = rstest_case_test("broken", "fn broken(#[case] amount: u32) { gate(amount ");
    assert_eq!(
        test_case_bound_literals(&test, "amount"),
        Vec::<String>::new()
    );
}

#[test]
fn constant_offset_operands_name_the_constant_and_signed_offset() {
    // #6671: `CURRENT - 2` offsets CURRENT by -2; it is never the literal 2.
    assert_eq!(
        constant_offset_operand("CURRENT - 2"),
        Some(("CURRENT", -2))
    );
    assert_eq!(
        constant_offset_operand("LIMIT+1_000"),
        Some(("LIMIT", 1000))
    );
    assert_eq!(constant_offset_operand("Self::MAX - 1"), Some(("MAX", -1)));
    assert_eq!(constant_offset_operand("CURRENT"), None);
    assert_eq!(constant_offset_operand("current - 2"), None);
    assert_eq!(constant_offset_operand("CURRENT - OTHER"), None);
    assert_eq!(constant_offset_operand("CURRENT - 2u32"), None);
    assert_eq!(constant_offset_operand("CURRENT - 2 - 1"), None);
    assert_eq!(constant_offset_operand("2 + CURRENT"), None);
}

#[test]
fn offset_integer_values_add_only_to_plain_decimal_constants() {
    // #6671 review: the offset applies to a plain decimal value only. A
    // suffixed or non-decimal initializer is never a `NamedConstant::Value`
    // and is refused here too, so no boundary is parsed from a guess.
    assert_eq!(offset_integer_value("7", -2).as_deref(), Some("5"));
    assert_eq!(offset_integer_value("1_000", 1).as_deref(), Some("1001"));
    assert_eq!(offset_integer_value("-3", -2).as_deref(), Some("-5"));
    assert_eq!(offset_integer_value("10u32", -2), None);
    assert_eq!(offset_integer_value("0x10", -2), None);
    assert_eq!(offset_integer_value("0b10", 1), None);
    assert_eq!(offset_integer_value(&i128::MAX.to_string(), 1), None);
    assert!(matches!(
        named_constant("const LIMIT: u32 = 0x10;\n", "LIMIT"),
        NamedConstant::Opaque
    ));
    assert!(matches!(
        named_constant("const LIMIT: u32 = 10u32;\n", "LIMIT"),
        NamedConstant::Opaque
    ));
}

/// #10819: a `let n = <literal>` that a tuple, struct, slice or `for` pattern
/// binds again names a different value at the call, so the literal must not be
/// resolved. Each rebinding is paired with a control that binds another name
/// and keeps the literal.
#[test]
fn a_literal_let_rebound_by_a_pattern_is_not_resolved() {
    let rebindings = [
        ("let (n, _m) = (9, 1);", "let (a, _m) = (9, 1);"),
        ("let Pair { n, .. } = pair;", "let Pair { a, .. } = pair;"),
        ("let [n, _] = [9, 1];", "let [a, _] = [9, 1];"),
        // The call sits inside the loop, where the pattern's `n` is the value
        // it reads (the repro of #10819); the control's loop binds `a` instead.
        (
            "for n in [9] { assert_eq!(gate(n), 0); }",
            "for a in [9] { assert_eq!(gate(a), 0); }",
        ),
        (
            "let Some(n) = opt else { return };",
            "let Some(a) = opt else { return };",
        ),
    ];
    for (rebinding, control) in rebindings {
        let body = format!("let n = 10;\n{rebinding}\nassert_eq!(gate(n), 0);");
        assert_eq!(test_let_bound_literal(&body, "n"), None, "{body}");
        let kept = format!("let n = 10;\n{control}\nassert_eq!(gate(n), 0);");
        assert_eq!(
            test_let_bound_literal(&kept, "n").as_deref(),
            Some("10"),
            "{kept}"
        );
    }
}

fn facts_test(name: &str, file: &str, body: &str) -> TestSummary {
    TestSummary {
        name: name.to_string(),
        file: std::path::PathBuf::from(file),
        start_line: 1,
        end_line: 8,
        body: body.into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    }
}

#[test]
fn same_file_tests_share_interned_let_binding_strings() {
    let index = RustIndex::default();
    let scan = FileValueScan::default();
    let first = facts_test(
        "below",
        "src/lib.rs",
        "fn below() { let expected = 100; discounted_total(expected, expected); }",
    );
    let second = facts_test(
        "above",
        "src/lib.rs",
        "fn above() { let expected = 100; discounted_total(expected, expected); }",
    );
    let first_facts = ValueEnvFacts::build(&first, &scan, &index);
    let second_facts = ValueEnvFacts::build(&second, &scan, &index);

    assert!(
        first_facts.shares_let_binding_value_with(&second_facts, "expected"),
        "two tests in one file must share the interned literal for the same let binding"
    );
    assert_eq!(scan.interned_string_count(), 2, "one key and one value");

    let seam = predicate_seam();
    let env = ValueEnv::new(&seam, &first_facts);
    assert_eq!(
        env.resolve("expected"),
        vec![("100".to_string(), ValueContext::FunctionArgument)]
    );
}

#[test]
fn different_files_do_not_share_interned_let_binding_strings() {
    let index = RustIndex::default();
    let first_scan = FileValueScan::default();
    let second_scan = FileValueScan::default();
    let first = facts_test(
        "lib",
        "src/lib.rs",
        "fn lib() { let expected = 100; discounted_total(expected, expected); }",
    );
    let second = facts_test(
        "other",
        "src/other.rs",
        "fn other() { let expected = 100; discounted_total(expected, expected); }",
    );
    let first_facts = ValueEnvFacts::build(&first, &first_scan, &index);
    let second_facts = ValueEnvFacts::build(&second, &second_scan, &index);

    assert!(
        !first_facts.shares_let_binding_value_with(&second_facts, "expected"),
        "file-scoped intern must not leak a process-global string table"
    );
}

#[test]
fn many_same_file_tests_pay_once_per_distinct_binding_string() {
    let index = RustIndex::default();
    let scan = FileValueScan::default();
    let mut facts = Vec::new();
    for index_in_file in 0..64 {
        let test = facts_test(
            &format!("case_{index_in_file}"),
            "src/lib.rs",
            "fn case() { let expected = 100; let threshold = 50; discounted_total(expected, threshold); }",
        );
        facts.push(ValueEnvFacts::build(&test, &scan, &index));
    }
    assert_eq!(
        scan.interned_string_count(),
        4,
        "64 tests must intern expected/100/threshold/50 once, not once per test"
    );
    assert!(
        facts[0].shares_let_binding_value_with(&facts[63], "threshold"),
        "the last test must still share the first test's interned threshold literal"
    );
}

#[test]
fn same_file_tests_share_interned_field_assignment_keys() {
    let index = RustIndex::default();
    let scan = FileValueScan::default();
    let mut facts = Vec::new();
    for index_in_file in 0..8 {
        let test = facts_test(
            &format!("case_{index_in_file}"),
            "src/lib.rs",
            "fn case() { let file = File::default(); file.body_model_version = SUPPORTED_VERSION; discounted_total(file.body_model_version); }",
        );
        facts.push(ValueEnvFacts::build(&test, &scan, &index));
    }
    assert!(
        facts[0].shares_field_assignment_keys_with(&facts[7], "file", "body_model_version"),
        "repeated field-assignment keys in one file must share interned object and field names"
    );
}

fn test_case_crate_test(body: &str, attrs: &[&str]) -> TestSummary {
    TestSummary {
        name: "prices".to_string(),
        file: std::path::PathBuf::from("tests/t.rs"),
        start_line: 1,
        end_line: 1,
        body: body.into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: attrs
            .iter()
            .map(|attr| (*attr).to_string())
            .collect::<Vec<_>>()
            .into(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    }
}

#[test]
fn test_case_rows_bind_every_parameter_positionally() {
    // #6641: `test_case` fills every parameter from the row, so the row's
    // input reaches the owner call as an rstest `#[case]` value does.
    let body = "fn prices(q: u32, expected: u32) { assert_eq!(price(q), expected); }";
    for attrs in [
        &["#[test_case(10, 90)]", "#[test_case(3, 30)]"][..],
        &["#[test_case::test_case(10, 90)]", "#[test_case(3, 30)]"][..],
        &[
            "#[::test_case::test_case(10, 90 ; \"ten\")]",
            "#[test_case(3, 30)]",
        ][..],
    ] {
        let test = test_case_crate_test(body, attrs);
        assert_eq!(
            test_case_bound_literals(&test, "q"),
            vec!["10", "3"],
            "{attrs:?}"
        );
        assert_eq!(
            test_case_bound_literals(&test, "expected"),
            vec!["90", "30"],
            "{attrs:?}"
        );
    }
}

#[test]
fn test_case_arrow_rows_bind_only_the_arguments_before_the_arrow() {
    let test = test_case_crate_test(
        "fn prices(q: u32) -> u32 { price(q) }",
        &[
            "#[test_case(10 => 90)]",
            "#[test_case(3 => 30 ; \"three\")]",
        ],
    );
    assert_eq!(test_case_bound_literals(&test, "q"), vec!["10", "3"]);
    // A `;` inside a quoted name or a string expectation does not end the
    // expectation (Devin review on #14844).
    let test = test_case_crate_test(
        "fn prices(q: u32) -> &'static str { label(q) }",
        &[
            "#[test_case(10 => \"a;b\")]",
            "#[test_case(3 => \"c\" ; \"three; below\")]",
            "#[test_case(4 => \"d;e\" ; \"four; below\")]",
        ],
    );
    assert_eq!(test_case_bound_literals(&test, "q"), vec!["10", "3", "4"]);
}

#[test]
fn test_case_rows_that_cannot_run_or_align_bind_nothing() {
    let body = "fn prices(q: u32, expected: u32) { assert_eq!(price(q), expected); }";
    // An ignored row never runs its inputs; a row whose cell count differs
    // from the parameters cannot be aligned. Each unreadable row is dropped
    // on its own: the readable row still binds.
    for attr in [
        "#[test_case(10, 90 => ignore)]",
        "#[test_case(10, 90 ; \"ignore ten\")]",
        "#[test_case(10, 90 ; \"inconclusive\")]",
        "#[test_case(10)]",
        "#[test_case(10, 90, 1)]",
        // Only a plain literal expectation keeps the body's checks meaning
        // what they say: `panics` passes when they fail, and the others hand
        // the result to other code.
        "#[test_case(10, 0 => panics)]",
        "#[test_case(10, 0 => panics \"overflow\")]",
        "#[test_case(10, 90 => matches Some(_))]",
        "#[test_case(10, 90 => with |v: ()| v)]",
        "#[test_case(10, 90 => using check)]",
        "#[test_case(10, 90 => it eq(90))]",
    ] {
        let test = test_case_crate_test(body, &[attr, "#[test_case(3, 30)]"]);
        assert_eq!(test_case_bound_literals(&test, "q"), vec!["3"], "{attr}");
    }
    // A string cell holding a comma, `=>` or `;` is one cell.
    let test = test_case_crate_test(
        "fn prices(label: &str, q: u32) { assert_eq!(price(q), 90); }",
        &["#[test_case(\"a,b => c; d\", 10)]", "#[test_case(',', 3)]"],
    );
    assert_eq!(test_case_bound_literals(&test, "q"), vec!["10", "3"]);
}

#[test]
fn test_case_rows_beside_rstest_rows_or_a_rebinding_bind_nothing() {
    let body = "fn prices(q: u32, expected: u32) { assert_eq!(price(q), expected); }";
    let test = test_case_crate_test(body, &["#[rstest]", "#[test_case(10, 90)]"]);
    assert!(test_case_bound_literals(&test, "q").is_empty());
    let test = test_case_crate_test(body, &["#[case(10, 90)]", "#[test_case(10, 90)]"]);
    assert!(test_case_bound_literals(&test, "q").is_empty());
    let test = test_case_crate_test(
        "fn prices(q: u32, expected: u32) { let q = 3; assert_eq!(price(q), expected); }",
        &["#[test_case(10, 90)]"],
    );
    assert!(test_case_bound_literals(&test, "q").is_empty());
    // A `#[should_panic]` function passes when its checks fail; an
    // `#[ignore]` one does not run.
    for attr in ["#[should_panic]", "#[ignore]"] {
        let test = test_case_crate_test(body, &["#[test_case(10, 90)]", attr]);
        assert!(test_case_bound_literals(&test, "q").is_empty(), "{attr}");
    }
    // Another macro named like the crate's attribute is not read.
    let test = test_case_crate_test(body, &["#[my_test_case(10, 90)]"]);
    assert!(test_case_bound_literals(&test, "q").is_empty());
}

#[test]
fn a_test_without_case_rows_is_not_parsed_for_its_arguments() {
    // A long plain test asks about every argument it passes; parsing its body
    // for each made the analysis time grow with the square of its length.
    let lets: String = (0..200)
        .map(|at| format!("    let v{at} = price({at});\n"))
        .collect();
    let test = facts_test("long", "src/lib.rs", &format!("fn long() {{\n{lets}}}"));
    let before = crate::analysis::syntax::nesting_parse_calls();
    for at in 0..200 {
        assert!(test_case_bound_literals(&test, &format!("v{at}")).is_empty());
    }
    assert_eq!(crate::analysis::syntax::nesting_parse_calls(), before);

    // A test with rows still reads its own parameter.
    let rows = test_case_crate_test(
        "fn prices(q: u32) { assert_eq!(price(q), 1); }",
        &["#[test_case(3)]"],
    );
    assert_eq!(test_case_bound_literals(&rows, "q"), vec!["3"]);
}

#[test]
fn one_scan_reports_every_rebinding_of_every_name() {
    let body = "fn t() {\n    let (a, b) = pair;\n    for b in rows {}\n    if let Some(c) = a {}\n    each(|c, d| c);\n    match d { a => 1 };\n    let e = 1;\n}";
    let shadowing = ShadowingPositions::scan(body, 10);
    let lines = |positions: &[SourcePosition]| {
        positions
            .iter()
            .map(|position| position.line)
            .collect::<Vec<_>>()
    };
    assert_eq!(lines(shadowing.non_simple_lets("a")), [11]);
    assert_eq!(lines(shadowing.non_simple_lets("b")), [11]);
    assert_eq!(lines(shadowing.non_lets("b")), [12]);
    assert_eq!(lines(shadowing.non_lets("c")), [13, 14]);
    assert!(shadowing.rebinds("d"));
    assert!(!shadowing.rebinds("e"), "a plain `let` is not a rebinding");
    assert!(!shadowing.rebinds("rows"), "a loop's source is only read");
}

#[test]
fn offset_positions_answer_any_order_of_offsets() {
    let text = "a\n  bc\nd";
    let mut positions = OffsetPositions::new(text, 5);
    let place = |position: SourcePosition| (position.line, position.column);
    assert_eq!(place(positions.at(7)), (7, 0));
    assert_eq!(place(positions.at(5)), (6, 1));
    assert_eq!(place(positions.at(0)), (5, 0));
    assert_eq!(place(positions.at(99)), (7, 1));
}
