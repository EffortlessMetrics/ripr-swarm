#![cfg(not(ripr_lib_test_skip = "analysis::facts"))]
use super::*;
use crate::analysis::facts::{FileFacts, OwnedRustIndex};
use crate::analysis::syntax::{LexicalRustSyntaxAdapter, RaRustSyntaxAdapter, RustSyntaxAdapter};
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

fn test_names(facts: &FileFacts) -> Vec<&str> {
    facts.tests.iter().map(|test| test.name.as_str()).collect()
}

fn index_test_names(index: &RustIndex) -> Vec<&str> {
    index
        .tests()
        .iter()
        .map(|test| test.name.as_str())
        .collect()
}

fn assert_non_test_functions(facts: &FileFacts, names: &[&str]) {
    for name in names {
        assert!(
            facts
                .functions
                .iter()
                .find(|function| function.name == *name)
                .is_some_and(|function| !function.source_role.is_evidence_role()),
            "ordinary function was incorrectly classified as a test: {name}"
        );
    }
}

#[test]
fn exact_classifier_accepts_supported_test_defining_attributes() {
    let supported = [
        "#[test]",
        "#[ tokio :: test (flavor = \"multi_thread\") ]",
        "#[async_std::test]",
        "#[actix_rt::test]",
        "#[::actix_web::test]",
        "#[test_log::test]",
        "#[test_log::test(tokio::test)]",
        "#[rstest]",
        "#[rstest::rstest]",
        "#[quickcheck]",
        "#[quickcheck_macros::quickcheck]",
        "#[wasm_bindgen_test(unsupported = test)]",
        "#[wasm_bindgen_test::wasm_bindgen_test]",
        "#[test_case(1)]",
        "#[test_case::test_case(1)]",
        "#[ntest::test_case(1)]",
        "#[test_matrix([1, 2])]",
        "#[test_case::test_matrix([1, 2])] // generated cases",
    ];

    for attribute in supported {
        assert!(
            normalized_test_attribute_path(attribute)
                .as_deref()
                .is_some_and(is_test_attribute_path),
            "supported test-defining attribute was not recognized: {attribute}"
        );
    }
}

#[test]
fn exact_classifier_rejects_prefix_lookalikes_and_ambiguous_attributes() {
    let unsupported = [
        "#[tokio::test_helper]",
        "#[async_std::test_config]",
        "#[actix_rt::test_helper]",
        "#[actix_web::rt::test]",
        "#[actix::test]",
        "#[test_log::test_helper]",
        "#[test_log::rt::test]",
        "#[rstest_helper]",
        "#[quickcheck_config]",
        "#[wasm_bindgen_test_helper]",
        "#[test_case_helper]",
        "#[test_matrix_config]",
        "#[cfg_attr(test, test)]",
        "#[test = \"custom\"]",
        "#[quickcheck(foo]",
        "#[test_case(1))]",
        "#[test] trailing_tokens",
        "#[proptest]",
        "#[doc(hidden)]",
    ];

    for attribute in unsupported {
        assert!(
            normalized_test_attribute_path(attribute)
                .as_deref()
                .is_none_or(|path| !is_test_attribute_path(path)),
            "non-test or ambiguous attribute was promoted: {attribute}"
        );
    }
}

#[test]
fn compile_out_helper_is_true_only_for_provably_false_cfgs() {
    assert!(attributes_compile_out_in_test_build(["#[cfg(any())]"]));
    assert!(attributes_compile_out_in_test_build([
        "#[test]",
        "#[cfg(not(test))]"
    ]));
    // Unknown atoms and true cfgs never drop a test.
    assert!(!attributes_compile_out_in_test_build([
        "#[cfg(feature = \"x\")]"
    ]));
    assert!(!attributes_compile_out_in_test_build(["#[cfg(test)]"]));
    assert!(!attributes_compile_out_in_test_build(["#[test]"]));
}

#[test]
fn test_under_a_cfg_that_is_false_in_a_test_build_is_not_a_test() -> Result<(), String> {
    // #6293: `#[cfg(any())]` and `#[cfg(not(test))]` remove the item from a
    // test build, so the test never runs and cannot be credited. A cfg ripr
    // cannot evaluate (a feature atom) keeps the test, as before.
    let source = r#"
#[cfg(any())]
#[test]
fn never_compiled() { assert!(true); }

#[cfg(not(test))]
#[test]
fn prod_only() { assert!(true); }

#[cfg(feature = "slow")]
#[test]
fn feature_gated() { assert!(true); }

#[test]
fn ordinary() { assert!(true); }
"#;
    for adapter in [
        &RaRustSyntaxAdapter as &dyn RustSyntaxAdapter,
        &LexicalRustSyntaxAdapter as &dyn RustSyntaxAdapter,
    ] {
        let mut facts = adapter.summarize_file(Path::new("src/lib.rs"), source)?;
        normalize_file_test_styles(&mut facts)?;
        assert_eq!(test_names(&facts), ["feature_gated", "ordinary"]);
        // A dead test body is evidence-only: not a test, and never a
        // production probe subject.
        for dead in ["never_compiled", "prod_only"] {
            assert!(
                facts
                    .functions
                    .iter()
                    .find(|function| function.name == dead)
                    .is_some_and(|function| function.source_role.is_evidence_role()
                        && function.source_role != FunctionSourceRole::TestAttribute),
                "{dead} must be an evidence-only role"
            );
        }
    }
    Ok(())
}

#[test]
fn multiline_false_cfg_on_the_lexical_fallback_is_not_a_test() -> Result<(), String> {
    // #6293: the lexical fallback saw only single-line `#[` attributes, so a
    // multi-line `#[cfg(\n any()\n)]` left the dead test in `facts.tests`.
    let source = "#[cfg(\n    any()\n)]\n#[test]\nfn never_compiled() { assert!(true); }\n\n#[cfg(\n    feature = \"slow\"\n)]\n#[test]\nfn feature_gated() { assert!(true); }\n\n#[test]\nfn ordinary() { assert!(true); }\n";
    let adapter = LexicalRustSyntaxAdapter;
    let mut facts = adapter.summarize_file(Path::new("src/lib.rs"), source)?;
    assert!(
        facts.used_lexical_fallback,
        "fixture must exercise the lexical fallback"
    );
    normalize_file_test_styles(&mut facts)?;
    assert_eq!(test_names(&facts), ["feature_gated", "ordinary"]);
    assert_evidence_only_dead_test(&facts, "never_compiled");
    Ok(())
}

fn lexical_normalized(source: &str) -> Result<FileFacts, String> {
    let adapter = LexicalRustSyntaxAdapter;
    let mut facts = adapter.summarize_file(Path::new("src/lib.rs"), source)?;
    assert!(
        facts.used_lexical_fallback,
        "fixture must exercise the lexical fallback"
    );
    normalize_file_test_styles(&mut facts)?;
    Ok(facts)
}

fn assert_evidence_only_dead_test(facts: &FileFacts, name: &str) {
    assert!(
        facts
            .functions
            .iter()
            .find(|function| function.name == name)
            .is_some_and(|function| function.source_role.is_evidence_role()
                && function.source_role != FunctionSourceRole::TestAttribute),
        "{name} must be an evidence-only role"
    );
    assert!(
        !test_names(facts).contains(&name),
        "{name} must not be credited as grip"
    );
}

fn padded_cfg_attribute(predicate: &str, pad_lines: usize) -> String {
    let mut source = format!("#[cfg(\n    {predicate}\n");
    for _ in 0..pad_lines {
        source.push_str("        // pad\n");
    }
    source.push_str(")]\n");
    source
}

#[test]
fn long_never_true_cfg_on_the_lexical_fallback_is_not_a_test() -> Result<(), String> {
    // #7043: the old backward join stopped after 32 lines, so a never-true
    // cfg past that window left `never_compiled` in `facts.tests`.
    let mut source = padded_cfg_attribute("any()", 40);
    source.push_str("#[test]\nfn never_compiled() { assert!(true); }\n\n");
    source.push_str("#[test]\nfn ordinary() { assert!(true); }\n");
    let facts = lexical_normalized(&source)?;
    assert_eq!(test_names(&facts), ["ordinary"]);
    assert_evidence_only_dead_test(&facts, "never_compiled");
    Ok(())
}

#[test]
fn comment_between_never_true_cfg_and_test_on_the_lexical_fallback_is_not_a_test()
-> Result<(), String> {
    // #7043 / #7050 review: a `//` (or `///`) line between the gate and the
    // function used to stop the backward walk, hiding the never-true cfg.
    let source = r#"
#[cfg(any())]
// not a gate
/// still not a gate
#[test]
fn never_compiled() { assert!(true); }

#[test]
fn ordinary() { assert!(true); }
"#;
    let facts = lexical_normalized(source)?;
    assert_eq!(test_names(&facts), ["ordinary"]);
    assert_evidence_only_dead_test(&facts, "never_compiled");
    Ok(())
}

#[test]
fn unclosed_attribute_on_the_lexical_fallback_keeps_the_following_test() -> Result<(), String> {
    // #7043: an unclosed `#[` must not swallow the rest of the file, attach a
    // distant never-true cfg, or drop a later complete `#[test]`. Fail open.
    let mut source = String::from("#[cfg(any())]\nfn other() { let _ = true; }\n\n#[\n");
    for _ in 0..512 {
        source.push_str("unclosed\n");
    }
    source.push_str("#[test]\nfn still_compiled() { assert!(true); }\n");
    let facts = lexical_normalized(&source)?;
    assert_eq!(test_names(&facts), ["still_compiled"]);
    Ok(())
}

#[test]
fn long_true_cfg_on_the_lexical_fallback_keeps_the_test() -> Result<(), String> {
    // Negative control: a >32-line `cfg(test)` is true in a test build, so
    // joining it must not compile the test out.
    let mut source = padded_cfg_attribute("test", 40);
    source.push_str("#[test]\nfn compiled() { assert!(true); }\n");
    let facts = lexical_normalized(&source)?;
    assert_eq!(test_names(&facts), ["compiled"]);
    Ok(())
}

#[test]
fn parser_facts_recognize_explicit_nonstandard_test_styles() -> Result<(), String> {
    let adapter = RaRustSyntaxAdapter;
    let mut facts = adapter.summarize_file(
        Path::new("src/lib.rs"),
        r#"
#[test]
fn standard_test() { assert!(true); }

#[tokio::test]
async fn tokio_test() { assert!(true); }

#[async_std::test]
async fn async_std_test() { assert!(true); }

#[rstest]
fn rstest_test() { assert!(true); }

#[rstest::rstest]
fn qualified_rstest() { assert!(true); }

#[quickcheck]
fn quickcheck_test(value: u8) -> bool { value == value }

#[quickcheck_macros::quickcheck]
fn qualified_quickcheck(value: u8) -> bool { value == value }

#[wasm_bindgen_test(unsupported = test)]
fn wasm_test() { assert!(true); }

#[wasm_bindgen_test::wasm_bindgen_test]
fn qualified_wasm() { assert!(true); }

#[test_case(1)]
fn test_case_test(value: i32) { assert_eq!(value, 1); }

#[test_case::test_case(1)]
fn qualified_test_case(value: i32) { assert_eq!(value, 1); }

#[ntest::test_case(1)]
fn ntest_case(value: i32) { assert_eq!(value, 1); }

#[test_matrix([1, 2])]
fn test_matrix_test(value: i32) { assert!(value > 0); }

#[test_case::test_matrix([1, 2])]
fn qualified_test_matrix(value: i32) { assert!(value > 0); }

#[tokio::test_helper]
fn tokio_lookalike() {}

#[rstest_helper]
fn rstest_lookalike() {}

#[test_case_helper]
fn test_case_lookalike() {}

#[quickcheck_config]
fn quickcheck_lookalike() {}

fn unannotated_helper() {}

#[cfg(test)]
mod tests {
    fn cfg_test_helper() {}

    #[tokio::test_helper]
    fn cfg_test_lookalike() {}
}
"#,
    )?;

    normalize_file_test_styles(&mut facts)?;

    assert_eq!(
        test_names(&facts),
        [
            "standard_test",
            "tokio_test",
            "async_std_test",
            "rstest_test",
            "qualified_rstest",
            "quickcheck_test",
            "qualified_quickcheck",
            "wasm_test",
            "qualified_wasm",
            "test_case_test",
            "qualified_test_case",
            "ntest_case",
            "test_matrix_test",
            "qualified_test_matrix",
        ]
    );
    assert_non_test_functions(
        &facts,
        &[
            "tokio_lookalike",
            "rstest_lookalike",
            "test_case_lookalike",
            "quickcheck_lookalike",
            "unannotated_helper",
        ],
    );
    assert!(
        facts
            .functions
            .iter()
            .find(|function| function.name == "cfg_test_helper")
            .is_some_and(|function| function.source_role == FunctionSourceRole::CfgTestModule),
        "cfg(test) helper role must remain the evidence-only cfg-test-module role"
    );
    assert!(
        facts
            .tests
            .iter()
            .all(|test| test.name != "cfg_test_helper"),
        "cfg(test) helper must not become an executable TestFact"
    );
    assert!(
        facts
            .functions
            .iter()
            .find(|function| function.name == "cfg_test_lookalike")
            .is_some_and(|function| function.source_role == FunctionSourceRole::CfgTestModule),
        "cfg(test) lookalike must retain its evidence-role function"
    );
    assert!(
        facts
            .tests
            .iter()
            .all(|test| test.name != "cfg_test_lookalike"),
        "cfg(test) lookalike must not remain an executable TestFact"
    );
    Ok(())
}

#[test]
fn normalizer_preserves_cfg_all_test_module_roles_in_both_conjunct_orders() -> Result<(), String> {
    let adapter = RaRustSyntaxAdapter;
    let mut facts = adapter.summarize_file(
        Path::new("src/lib.rs"),
        r#"
#[cfg(all(feature = "slow", test))]
mod slow_tests {
    fn test_second_helper() {}

    #[test]
    fn test_second_case() { assert!(true); }
}

#[cfg(all(test, feature = "slow"))]
mod test_first_tests {
    fn test_first_helper() {}
}

#[cfg(any(test, feature = "slow"))]
mod any_tests {
    fn any_helper() {}
}
"#,
    )?;

    normalize_file_test_styles(&mut facts)?;

    for helper in ["test_second_helper", "test_first_helper"] {
        assert!(
            facts
                .functions
                .iter()
                .find(|function| function.name == helper)
                .is_some_and(|function| function.source_role == FunctionSourceRole::CfgTestModule),
            "{helper} must keep its producer-owned cfg-test evidence role"
        );
        assert!(
            facts.tests.iter().all(|test| test.name != helper),
            "{helper} must not become an executable TestFact"
        );
    }
    assert!(
        facts
            .tests
            .iter()
            .any(|test| test.name == "test_second_case"),
        "the executable test inside the test-second cfg(all(...)) module is unaffected"
    );
    assert!(
        facts
            .functions
            .iter()
            .find(|function| function.name == "any_helper")
            .is_some_and(|function| !function.source_role.is_evidence_role()),
        "cfg(any(test, ..)) modules do not grant test roles"
    );
    Ok(())
}

#[test]
fn normalizer_preserves_producer_roles_for_shared_authority_spellings() -> Result<(), String> {
    // #3530: the preservation walk consumes the shared cfg-predicate
    // authority, so whitespace variants and multi-line attribute spellings
    // the producer accepts keep their evidence role, while a non-test cfg
    // gate still fails closed. Reverting the walk to a drifted line matcher
    // demotes the first two helpers and fails this test.
    let source = "\
#[ cfg(test) ]
mod whitespace_gate {
    fn whitespace_helper() {}
}

#[cfg(
    all(unix, test)
)]
mod multiline_gate {
    fn multiline_helper() {}
}

#[cfg(unix)]
mod production_gate {
    fn production_helper() {}
}
";
    let mut facts = FileFacts {
        path: PathBuf::from("src/lib.rs"),
        functions: vec![
            cfg_function_fact("whitespace_helper", 3),
            cfg_function_fact("multiline_helper", 10),
            cfg_function_fact("production_helper", 15),
        ],
        source: source.into(),
        ..FileFacts::default()
    };

    normalize_file_test_styles(&mut facts)?;

    for name in ["whitespace_helper", "multiline_helper"] {
        assert!(
            facts
                .functions
                .iter()
                .find(|function| function.name == name)
                .is_some_and(|function| function.source_role == FunctionSourceRole::CfgTestModule),
            "{name} must keep its producer-owned cfg-test evidence role through the shared authority"
        );
        assert!(
            facts.tests.iter().all(|test| test.name != name),
            "{name} must stay evidence-only without an executable TestFact"
        );
    }
    assert!(
        facts
            .functions
            .iter()
            .find(|function| function.name == "production_helper")
            .is_some_and(|function| !function.source_role.is_evidence_role()),
        "a cfg gate without a test requirement must fail closed"
    );
    Ok(())
}

fn cfg_function_fact(name: &str, start_line: usize) -> FunctionFact {
    FunctionFact {
        id: crate::domain::SymbolId(format!("src/lib.rs::{name}:{start_line}")),
        name: name.to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line,
        end_line: start_line,
        body: String::new().into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        // Models the parser producer's evidence-only cfg-test-module output.
        source_role: FunctionSourceRole::CfgTestModule,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        item: Default::default(),
        impl_context: Default::default(),
    }
}

#[test]
fn lexical_facts_share_exact_test_style_recognition() -> Result<(), String> {
    let adapter = LexicalRustSyntaxAdapter;
    let mut facts = adapter.summarize_file(
        Path::new("tests/unconventional.rs"),
        r#"
#[test]
fn standard_test() { assert!(true); }

#[ quickcheck ]
fn whitespace_quickcheck(value: u8) -> bool { value == value }

#[quickcheck_macros::quickcheck]
fn qualified_quickcheck(value: u8) -> bool { value == value }

#[test_case (1)]
fn parameterized_case(value: i32) { assert_eq!(value, 1); }

#[wasm_bindgen_test(unsupported = test)]
fn wasm_case() { assert!(true); }

#[rstest_helper]
fn rstest_lookalike() {}

#[tokio::test_helper]
fn tokio_lookalike() {}

#[cfg_attr(test, test)]
fn conditional_test_attribute() {}

#[cfg_attr(feature = "extra", test)]
fn unevaluated_conditional_test_attribute() {}
"#,
    )?;

    normalize_file_test_styles(&mut facts)?;

    assert_eq!(
        test_names(&facts),
        [
            "standard_test",
            "whitespace_quickcheck",
            "qualified_quickcheck",
            "parameterized_case",
            "wasm_case",
            "conditional_test_attribute",
            // `cfg_attr(test, test)` is a test in a test build; a predicate
            // the evaluator cannot read does not make one.
        ]
    );
    assert!(
        facts.tests.iter().all(|test| test.attrs.is_empty()),
        "lexical fallback must not invent parser-backed attribute facts"
    );
    assert_non_test_functions(
        &facts,
        &[
            "rstest_lookalike",
            "tokio_lookalike",
            "unevaluated_conditional_test_attribute",
        ],
    );
    Ok(())
}

#[test]
fn build_paths_normalize_parser_and_fallback_test_roles() -> Result<(), Box<dyn Error>> {
    struct Cleanup(PathBuf);

    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let root = std::env::temp_dir().join(format!("ripr-test-styles-{stamp}"));
    let _cleanup = Cleanup(root.clone());
    fs::create_dir_all(root.join("src"))?;
    fs::create_dir_all(root.join("tests"))?;
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname='test-styles'\nversion='0.1.0'\nedition='2024'\n",
    )?;
    fs::write(
        root.join("src/lib.rs"),
        r#"
#[quickcheck]
fn parser_property(value: u8) -> bool { value == value }

#[tokio::test_helper]
fn parser_lookalike() {}
"#,
    )?;
    fs::write(
        root.join("tests/fallback.rs"),
        r#"
this is intentionally invalid rust

#[ quickcheck ]
fn fallback_property(value: u8) -> bool { value == value }

#[rstest_helper]
fn fallback_lookalike() {}
"#,
    )?;

    let files = vec![
        PathBuf::from("src/lib.rs"),
        PathBuf::from("tests/fallback.rs"),
    ];
    let index = super::super::build_index(&root, &files).map_err(std::io::Error::other)?;
    let expected_tests = ["parser_property", "fallback_property"];
    assert_eq!(index_test_names(&index), expected_tests);

    let loaded_files = files
        .iter()
        .map(|file| fs::read(root.join(file)).map(|bytes| (file.clone(), bytes)))
        .collect::<Result<Vec<_>, _>>()?;
    let cold_cached = super::super::build_index_from_loaded_files_with_cache_and_test_harnesses(
        &root,
        &loaded_files,
        &[],
    )
    .map_err(std::io::Error::other)?;
    let warm_cached = super::super::build_index_from_loaded_files_with_cache_and_test_harnesses(
        &root,
        &loaded_files,
        &[],
    )
    .map_err(std::io::Error::other)?;
    assert_eq!(index_test_names(&cold_cached.index), expected_tests);
    assert_eq!(index_test_names(&warm_cached.index), expected_tests);
    assert!(
        index
            .files()
            .get(Path::new("tests/fallback.rs"))
            .is_some_and(|facts| facts.used_lexical_fallback),
        "invalid source must exercise the lexical fallback producer"
    );
    assert!(
        index
            .functions()
            .iter()
            .find(|function| function.name == "parser_lookalike")
            .is_some_and(|function| !function.source_role.is_evidence_role())
    );
    assert!(
        index
            .functions()
            .iter()
            .find(|function| function.name == "fallback_lookalike")
            .is_some_and(|function| !function.source_role.is_evidence_role())
    );
    Ok(())
}

/// Role-mapping table (#3531): each producer path lands in exactly one typed
/// `FunctionSourceRole`, pinned through the full `build_index` pipeline so a
/// drifted producer, normalizer, or promotion path cannot silently re-collapse
/// the roles into one bit.
#[test]
fn function_role_table_maps_every_producer_path_to_one_typed_role()
-> Result<(), Box<dyn std::error::Error>> {
    struct Cleanup(PathBuf);

    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let root = std::env::temp_dir().join(format!("ripr-role-table-{stamp}"));
    let _cleanup = Cleanup(root.clone());
    fs::create_dir_all(root.join("src"))?;
    fs::create_dir_all(root.join("tests"))?;
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname='role-table'\nversion='0.1.0'\nedition='2024'\n",
    )?;
    fs::write(
        root.join("src/lib.rs"),
        r#"
pub fn ordinary_production() -> i32 { 1 }

#[test]
fn plain_attribute_test() { assert_eq!(ordinary_production(), 1); }

#[cfg(test)]
mod tests {
    fn cfg_test_helper() -> i32 { super::ordinary_production() }

    #[test]
    fn attribute_test_inside_cfg_test_module() {
        assert_eq!(super::ordinary_production(), 1);
    }
}

#[cfg(all(feature = "slow", test))]
mod test_second_gate {
    fn cfg_all_helper_test_second() -> i32 { super::ordinary_production() }
}

#[cfg(all(test, feature = "slow"))]
mod test_first_gate {
    fn cfg_all_helper_test_first() -> i32 { super::ordinary_production() }
}

#[cfg(any(test, feature = "slow"))]
mod any_gate {
    fn any_gate_helper() -> i32 { 2 }
}

#[cfg_attr(test, test)]
fn cfg_attr_lookalike() {}
#[cfg_attr(feature = "extra", test)]
fn cfg_attr_unevaluated_lookalike() {}

#[quickcheck]
fn normalizer_credits_explicit_attribute(value: u8) -> bool { value == value }

#[test_case(1)]
fn promoted_parameterized_expansion(value: i32) {
    assert_eq!(value, 1);
}

#[kani::proof]
fn proof_harness_item() { assert_eq!(ordinary_production(), 1); }

#[cfg_attr(kani, kani::proof)]
fn proof_harness_cfg_attr() {}

#[my::kani::proof]
fn proof_attribute_lookalike() {}

#[test]
#[kani::proof]
fn test_attribute_beats_proof_attribute() {}
"#,
    )?;
    // Invalid syntax forces the lexical fallback producer for this file.
    fs::write(
        root.join("tests/integration_fallback.rs"),
        r#"
this is intentionally invalid rust

#[test]
fn fallback_attribute_test() { assert!(true); }

#[kani::proof]
fn fallback_proof_harness() {}

fn fallback_unannotated_helper() -> i32 { 3 }
"#,
    )?;
    // Valid `tests/**` file: parsed by the parser producer.
    fs::write(
        root.join("tests/suite.rs"),
        r#"
fn helper_beside_test() -> i32 { 4 }

#[test]
fn integration_test() {
    assert_eq!(helper_beside_test(), 4);
}
"#,
    )?;

    let files = vec![
        PathBuf::from("src/lib.rs"),
        PathBuf::from("tests/integration_fallback.rs"),
        PathBuf::from("tests/suite.rs"),
    ];
    let index = super::super::build_index(&root, &files).map_err(std::io::Error::other)?;

    let role_of = |file: &str, name: &str| -> Result<FunctionSourceRole, String> {
        index
            .functions()
            .iter()
            .find(|function| function.file == Path::new(file) && function.name == name)
            .map(|function| function.source_role)
            .ok_or_else(|| format!("missing function fact for {file}::{name}"))
    };

    // (file, function, expected role, producer that owns the classification)
    let table: &[(&str, &str, FunctionSourceRole, &str)] = &[
        (
            "src/lib.rs",
            "ordinary_production",
            FunctionSourceRole::Production,
            "parser: no attribute, no test-required module",
        ),
        (
            "src/lib.rs",
            "plain_attribute_test",
            FunctionSourceRole::TestAttribute,
            "parser: exact test-defining attribute",
        ),
        (
            "src/lib.rs",
            "cfg_test_helper",
            FunctionSourceRole::CfgTestModule,
            "parser: cfg-test module membership, no TestFact",
        ),
        (
            "src/lib.rs",
            "attribute_test_inside_cfg_test_module",
            FunctionSourceRole::TestAttribute,
            "parser: exact attribute wins over module membership",
        ),
        (
            "src/lib.rs",
            "cfg_all_helper_test_second",
            FunctionSourceRole::CfgTestModule,
            "parser: cfg(all(feature, test)) test-second conjunct",
        ),
        (
            "src/lib.rs",
            "cfg_all_helper_test_first",
            FunctionSourceRole::CfgTestModule,
            "parser: cfg(all(test, feature)) test-first conjunct",
        ),
        (
            "src/lib.rs",
            "any_gate_helper",
            FunctionSourceRole::Production,
            "parser: cfg(any(...)) never requires test; fail closed",
        ),
        (
            "src/lib.rs",
            "cfg_attr_lookalike",
            FunctionSourceRole::TestAttribute,
            "parser: cfg_attr(test, test) introduces test under a predicate known true",
        ),
        (
            "src/lib.rs",
            "cfg_attr_unevaluated_lookalike",
            FunctionSourceRole::Production,
            "parser: a cfg_attr predicate the evaluator cannot read never promotes",
        ),
        (
            "src/lib.rs",
            "normalizer_credits_explicit_attribute",
            FunctionSourceRole::TestAttribute,
            "normalizer: exact attribute vocabulary the parser table misses",
        ),
        (
            "src/lib.rs",
            "promoted_parameterized_expansion",
            FunctionSourceRole::ParameterizedExpansion,
            "promotion: explicit test_case attribute keeps its provenance",
        ),
        (
            "tests/integration_fallback.rs",
            "fallback_attribute_test",
            FunctionSourceRole::TestAttribute,
            "lexical fallback: exact attribute prefix (provenance on the file fact)",
        ),
        (
            "tests/integration_fallback.rs",
            "fallback_unannotated_helper",
            FunctionSourceRole::Production,
            "lexical fallback: no attribute seen",
        ),
        (
            "tests/suite.rs",
            "helper_beside_test",
            FunctionSourceRole::Production,
            "parser: tests/** helper role is Production; the file-level SourceRole \
             keeps it out of production subjects at consumers",
        ),
        (
            "tests/suite.rs",
            "integration_test",
            FunctionSourceRole::TestAttribute,
            "parser: integration test attribute",
        ),
        (
            "src/lib.rs",
            "proof_harness_item",
            FunctionSourceRole::ProofHarness,
            "normalizer: exact kani::proof attribute, not a test and not production",
        ),
        (
            "src/lib.rs",
            "proof_harness_cfg_attr",
            FunctionSourceRole::ProofHarness,
            "normalizer: kani::proof introduced by cfg_attr",
        ),
        (
            "src/lib.rs",
            "proof_attribute_lookalike",
            FunctionSourceRole::Production,
            "normalizer: my::kani::proof is not the exact proof path",
        ),
        (
            "src/lib.rs",
            "test_attribute_beats_proof_attribute",
            FunctionSourceRole::TestAttribute,
            "normalizer: a test attribute keeps its existing refusal path",
        ),
        (
            "tests/integration_fallback.rs",
            "fallback_proof_harness",
            FunctionSourceRole::ProofHarness,
            "lexical fallback: same exact proof attribute authority",
        ),
    ];

    for (file, name, expected, producer) in table {
        let actual = role_of(file, name).map_err(std::io::Error::other)?;
        assert_eq!(
            actual, *expected,
            "role mismatch for {file}::{name} ({producer})"
        );
    }

    // Executable-test membership stays TestFact-driven: evidence-only roles
    // never register a TestFact.
    let test_names: Vec<&str> = index
        .tests()
        .iter()
        .map(|test| test.name.as_str())
        .collect();
    for evidence_only in [
        "cfg_test_helper",
        "cfg_all_helper_test_second",
        "cfg_all_helper_test_first",
    ] {
        assert!(
            !test_names.contains(&evidence_only),
            "{evidence_only} must stay evidence-only without an executable TestFact"
        );
    }
    for executable in [
        "plain_attribute_test",
        "attribute_test_inside_cfg_test_module",
        "promoted_parameterized_expansion",
        "fallback_attribute_test",
        "integration_test",
    ] {
        assert!(
            test_names.contains(&executable),
            "{executable} must register an executable TestFact"
        );
    }

    // The serialized spelling is part of the on-disk file-fact cache identity;
    // pin the snake_case names so silent renames cannot drift cached entries.
    assert_eq!(
        serde_json::to_value(FunctionSourceRole::CfgTestModule).map_err(std::io::Error::other)?,
        serde_json::json!("cfg_test_module")
    );
    assert_eq!(
        serde_json::to_value(FunctionSourceRole::ParameterizedExpansion)
            .map_err(std::io::Error::other)?,
        serde_json::json!("parameterized_expansion")
    );
    Ok(())
}

#[test]
fn normalization_identity_keys_borrow_body_storage() -> Result<(), String> {
    let facts = RaRustSyntaxAdapter.summarize_file(
        Path::new("src/ownership.rs"),
        "#[test] fn pins_value() { assert_eq!(1 + 2, 3); }",
    )?;
    let function = facts.functions.first().ok_or("fixture function")?;
    let test = facts.tests.first().ok_or("fixture test")?;
    assert!(!function.body.is_empty());
    assert!(!test.body.is_empty());
    let key = FunctionKey::from_function(function);
    assert_eq!(key.body.as_ptr(), function.body.as_ptr());
    assert_eq!(key.name.as_ptr(), function.name.as_ptr());
    let key = FunctionKey::from_test(test);
    assert_eq!(key.body.as_ptr(), test.body.as_ptr());
    assert_eq!(key.name.as_ptr(), test.name.as_ptr());
    Ok(())
}

fn normalization_fixture_index() -> Result<RustIndex, String> {
    let mut index = RustIndex::default();
    for (file, source) in [
        (
            "src/a.rs",
            "pub fn value() -> i32 { 3 }\n#[test] fn pins() { assert_eq!(value(), 3); }\n#[cfg(test)] mod tests { fn helper() -> i32 { 4 } }",
        ),
        (
            "src/b.rs",
            "#[tokio::test] async fn asynchronous() { assert!(true); }\n#[tokio::test_helper] fn lookalike() {}\n#[test_case(1)] fn parameterized(n: i32) { assert_eq!(n, 1); }",
        ),
    ] {
        let facts = RaRustSyntaxAdapter.summarize_file(Path::new(file), source)?;
        index.insert_file(PathBuf::from(file), facts, true);
    }
    Ok(index)
}

/// Frozen pre-repair aggregation oracle. The per-file role authority is shared;
/// only the formerly owning whole-index maps are reproduced here.
fn legacy_normalization_aggregate(index: &mut OwnedRustIndex) -> Result<(), String> {
    for facts in index.files.values_mut() {
        legacy_normalize_file_test_styles(facts)?;
    }
    let mut roles = BTreeMap::new();
    let mut tests = BTreeMap::new();
    for facts in index.files.values() {
        for function in &facts.functions {
            roles.insert(
                (
                    function.file.clone(),
                    function.start_line,
                    function.end_line,
                    function.name.clone(),
                    function.body.clone(),
                ),
                function.source_role,
            );
        }
        for test in &facts.tests {
            tests.insert(
                (
                    test.file.clone(),
                    test.start_line,
                    test.end_line,
                    test.name.clone(),
                    test.body.clone(),
                ),
                test.clone(),
            );
        }
    }
    for function in &mut index.functions {
        let key = (
            function.file.clone(),
            function.start_line,
            function.end_line,
            function.name.clone(),
            function.body.clone(),
        );
        if let Some(role) = roles.get(&key) {
            function.source_role = *role;
        }
    }
    let mut normalized = Vec::new();
    for function in &index.functions {
        if !function.source_role.is_evidence_role() {
            continue;
        }
        let key = (
            function.file.clone(),
            function.start_line,
            function.end_line,
            function.name.clone(),
            function.body.clone(),
        );
        if let Some(test) = tests.remove(&key) {
            normalized.push(test);
        }
    }
    index.tests = normalized;
    Ok(())
}

#[test]
fn borrowed_normalization_matches_owned_reference_with_duplicate_coordinates() -> Result<(), String>
{
    let mut actual = normalization_fixture_index()?;
    let original = actual
        .functions()
        .iter()
        .find(|function| function.name == "pins")
        .ok_or("pins function")?
        .clone();
    let mut other_body = original.clone();
    other_body.body = format!(
        "{} /* distinct body at identical coordinates */",
        other_body.body.as_str()
    )
    .into();
    // A prefix-only lookup would incorrectly promote this unmatched body.
    // Keep a distinct role so equality cannot pass merely because the first
    // original function already consumed the sole matching TestFact.
    other_body.source_role = FunctionSourceRole::Production;
    actual.push_function(other_body);
    actual.push_function(original);
    let mut expected: OwnedRustIndex =
        serde_json::from_value(serde_json::to_value(&actual).map_err(|error| error.to_string())?)
            .map_err(|error| error.to_string())?;
    legacy_normalization_aggregate(&mut expected)?;
    normalize_index_test_styles(&mut actual)?;
    assert_eq!(
        serde_json::to_value(&actual).map_err(|error| error.to_string())?,
        serde_json::to_value(&expected).map_err(|error| error.to_string())?
    );
    assert!(!actual.tests().is_empty());
    Ok(())
}

#[test]
fn normalization_observes_cancellation_inside_function_walk() -> Result<(), String> {
    use crate::analysis::cancellation::{AnalysisCancellationToken, with_token};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use std::time::{Duration, Instant};
    let mut index = normalization_fixture_index()?;
    // If the first file's inner checkpoints are missing, the later global
    // checkpoints can still return the same error/count after touching file b.
    // This sentinel must remain untouched when cancellation happens in file a.
    let sentinel = index
        .files
        .get(Path::new("src/b.rs"))
        .ok_or("sentinel file")?
        .functions
        .iter()
        .copied()
        .find(|&id| index.function_facts[id].name == "lookalike")
        .ok_or("second-file sentinel")?;
    index.function_facts[sentinel].source_role = FunctionSourceRole::CfgTestModule;
    let start = Instant::now();
    let calls = Arc::new(AtomicUsize::new(0));
    let observed = Arc::clone(&calls);
    let token = AnalysisCancellationToken::with_budget(
        start,
        Duration::from_secs(1),
        Arc::new(move || {
            if observed.fetch_add(1, Ordering::SeqCst) >= 3 {
                start + Duration::from_secs(1)
            } else {
                start
            }
        }),
    );
    let result = with_token(&token, || normalize_index_test_styles(&mut index));
    assert_eq!(
        result.err().as_deref(),
        Some("analysis cancelled: DeadlineExceeded")
    );
    assert_eq!(calls.load(Ordering::SeqCst), 4);
    let untouched = index
        .files()
        .get(Path::new("src/b.rs"))
        .and_then(|facts| {
            facts
                .functions
                .iter()
                .find(|function| function.name == "lookalike")
        })
        .ok_or("retained second-file sentinel")?;
    assert_eq!(untouched.source_role, FunctionSourceRole::CfgTestModule);
    Ok(())
}

// Frozen ddf76083 per-file normalization oracle for expanded-input parity.
fn legacy_normalize_file_test_styles(facts: &mut FileFacts) -> Result<(), String> {
    let mut existing_tests = std::mem::take(&mut facts.tests)
        .into_iter()
        .map(|test| ((test.start_line, test.name.clone()), test))
        .collect::<BTreeMap<_, _>>();
    let lexical_lines = facts
        .used_lexical_fallback
        .then(|| facts.source.lines().collect::<Vec<_>>());
    let mut normalized_tests = Vec::new();

    for function in &mut facts.functions {
        cancellation::checkpoint()?;
        let key = (function.start_line, function.name.clone());
        let existing_test = existing_tests.remove(&key);
        let has_test_attribute = match lexical_lines.as_deref() {
            Some(lines) => {
                attributes_define_test(lexical_attributes_before(lines, function.start_line))
            }
            None => attributes_define_test(function.attrs.iter().map(String::as_str)),
        };

        // Parser-backed cfg(test) helpers are evidence-role functions without
        // executable TestFacts. Preserve that producer-owned distinction while
        // correcting prefix lookalikes that arrived with a TestFact.
        let preserve_cfg_test_role = !has_test_attribute
            && function.source_role.is_evidence_role()
            && is_inside_cfg_test_module(&facts.source, function.start_line);
        // The normalizer's role law (#3531): the exact attribute vocabulary
        // makes the function an executable test, the preserved cfg-test walk
        // keeps evidence-only helper role, and everything else demotes to
        // production — the same bit the boolean recomputed before the typed
        // role existed. A promotion-claimed expansion keeps its explicit
        // test-case provenance; the normalizer credits the same exact
        // attribute family, so this only preserves which producer said so.
        let promotion_claimed_expansion =
            function.source_role == FunctionSourceRole::ParameterizedExpansion;
        function.source_role = if has_test_attribute {
            if promotion_claimed_expansion {
                FunctionSourceRole::ParameterizedExpansion
            } else {
                FunctionSourceRole::TestAttribute
            }
        } else if preserve_cfg_test_role {
            FunctionSourceRole::CfgTestModule
        } else {
            FunctionSourceRole::Production
        };

        if has_test_attribute {
            normalized_tests.push(match existing_test {
                Some(test) => test,
                None => test_fact_from_function(function),
            });
        }
    }

    facts.tests = normalized_tests;
    Ok(())
}

fn normalize_file_test_styles(facts: &mut FileFacts) -> Result<(), String> {
    let path = facts.path.clone();
    let mut index = RustIndex::default();
    index.insert_file(path.clone(), std::mem::take(facts), false);
    let file = index
        .files
        .get_mut(&path)
        .ok_or("normalization fixture file")?;
    normalize_indexed_file_test_styles(
        file,
        &mut index.function_facts,
        &mut index.test_facts,
        FileAliasCredit::default(),
        None,
    )?;
    *facts = index.owned_file(&path).ok_or("normalized fixture file")?;
    Ok(())
}

#[test]
fn equal_function_keys_keep_distinct_local_context_and_legacy_flat_roles() -> Result<(), String> {
    let shared_path = Path::new("src/shared.rs");
    let mut gated = RaRustSyntaxAdapter.summarize_file(
        shared_path,
        "#[cfg(test)]\nmod tests {\nfn helper() -> usize { 7 }\n}\n",
    )?;
    let function = gated
        .functions
        .iter()
        .find(|function| function.name == "helper")
        .ok_or("gated helper")?
        .clone();
    assert_eq!(function.source_role, FunctionSourceRole::CfgTestModule);
    gated.functions = vec![function.clone()];
    let mut plain = gated.clone();
    plain.source = "\n\nfn helper() -> usize { 7 }\n".into();
    // #5415 step 2: the swapped source no longer shares the cloned spans'
    // allocation, so the attached wire inlines those children (same text).
    let mut actual = RustIndex::default();
    actual.insert_file(PathBuf::from("a-context.rs"), gated, true);
    actual.insert_file(PathBuf::from("z-context.rs"), plain, true);
    let mut expected: OwnedRustIndex =
        serde_json::from_value(serde_json::to_value(&actual).map_err(|error| error.to_string())?)
            .map_err(|error| error.to_string())?;
    legacy_normalization_aggregate(&mut expected)?;
    assert_eq!(
        expected.files[Path::new("a-context.rs")].functions[0].source_role,
        FunctionSourceRole::CfgTestModule
    );
    assert!(
        expected
            .functions
            .iter()
            .all(|function| function.source_role == FunctionSourceRole::Production)
    );
    normalize_index_test_styles(&mut actual)?;
    actual.finalize()?;
    assert_eq!(
        serde_json::to_value(&actual).map_err(|error| error.to_string())?,
        serde_json::to_value(&expected).map_err(|error| error.to_string())?
    );
    let local_gated = actual
        .files()
        .get(Path::new("a-context.rs"))
        .ok_or("local gated occurrence")?;
    let local_plain = actual
        .files()
        .get(Path::new("z-context.rs"))
        .ok_or("local plain occurrence")?;
    assert!(!std::ptr::eq(
        actual.functions().at(0),
        local_gated.functions.at(0)
    ));
    assert!(std::ptr::eq(
        actual.functions().at(1),
        local_plain.functions.at(0)
    ));
    assert_eq!(
        actual.function_facts.len(),
        3,
        "only the genuine role divergence creates a distinct normalized occurrence"
    );
    Ok(())
}

/// The one-walk table (#5363) must give every function line the answer the
/// per-function prefix walk gives, including lines inside a multi-line
/// attribute, where the prefix walk stops mid-attribute.
fn assert_table_matches_prefix_walks(source: &str, label: &str) {
    let table = cfg_test_module_lines(source);
    for start_line in 1..=source.lines().count() + 2 {
        assert_eq!(
            inside_cfg_test_module_at(&table, source, start_line),
            is_inside_cfg_test_module(source, start_line),
            "{label} line {start_line}"
        );
    }
}

#[test]
fn one_walk_cfg_test_table_answers_like_each_prefix_walk() -> Result<(), Box<dyn Error>> {
    let shapes = [
        "#[cfg(test)]\nmod tests {\n    fn helper() {}\n}\nfn production() {}\n",
        "#[cfg(\n    test\n)]\nmod tests {\n    #[cfg(\n        feature = \"x\"\n    )]\n    fn helper() {}\n}\n",
        "#[cfg(test)] #[doc = \"x\"] mod tests {\n    mod inner {\n        fn helper() {}\n    }\n}\nmod later { fn f() {} }\n",
        // An unclosed attribute must not swallow the rest of the file.
        "#[cfg(test\nmod tests {\n    fn helper() {}\n}\n",
        "",
    ];
    for (at, source) in shapes.iter().enumerate() {
        assert_table_matches_prefix_walks(source, &format!("shape {at}"));
    }
    // Lines inside a multi-line attribute take the slow path; the table
    // must mark them rather than guess.
    let table = cfg_test_module_lines(shapes[1]);
    assert_eq!(table[1], None, "premise: line 2 sits inside the attribute");
    // Every other line starts a walk step, so the table answers it without
    // the per-function prefix walk this table replaces.
    let table = cfg_test_module_lines(shapes[0]);
    assert!(
        table.iter().all(Option::is_some),
        "single-line steps must all be answered from the one walk: {table:?}"
    );
    // Expected answers written out by hand, independent of the shared walk:
    // inside `mod tests` after its opening line, outside after its `}`.
    assert_eq!(
        table,
        vec![
            Some(false),
            Some(false),
            Some(true),
            Some(true),
            Some(false),
            Some(false),
        ]
    );
    // A deep non-test nest after the test module stays outside it.
    let deep = format!(
        "#[cfg(test)]\nmod tests {{\n    fn helper() {{}}\n}}\nfn generated() {{\n{}{}}}\n",
        "{\n".repeat(200),
        "}\n".repeat(200)
    );
    let table = cfg_test_module_lines(&deep);
    assert_eq!(table[2], Some(true));
    assert!(table[4..].iter().all(|entry| *entry == Some(false)));
    assert_table_matches_prefix_walks(&deep, "deep nest");

    // An independent corpus: this crate's own small files with test modules.
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut pending = vec![root];
    let mut checked = 0;
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(&dir)? {
            let path = entry?.path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
                let source = fs::read_to_string(&path)?;
                if source.contains("cfg(test)") && source.lines().count() <= 400 {
                    assert_table_matches_prefix_walks(&source, &path.display().to_string());
                    checked += 1;
                }
            }
        }
    }
    assert!(checked > 20, "only {checked} files checked");
    Ok(())
}

#[test]
fn direct_cfg_helpers_have_evidence_role_on_parser_and_lexical_paths() -> Result<(), String> {
    let source = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/source-role-corpus/cases/direct_cfg_helpers/src/lib.rs"
    ));
    for adapter in [
        &RaRustSyntaxAdapter as &dyn RustSyntaxAdapter,
        &LexicalRustSyntaxAdapter as &dyn RustSyntaxAdapter,
    ] {
        let mut facts = adapter.summarize_file(Path::new("src/lib.rs"), source)?;
        normalize_file_test_styles(&mut facts)?;
        assert_eq!(test_names(&facts), ["fixture_contracts"]);
        assert_non_test_functions(
            &facts,
            &[
                "production_lease",
                "alternative_control",
                "nontest_control",
                "lookalike_control",
            ],
        );
        for name in ["standalone_helper", "conjunct_helper"] {
            assert_evidence_only_dead_test(&facts, name);
        }
    }
    Ok(())
}

const ALIAS_ROOT: &str = "use my_macros::wrapped_test as test;\npub fn value() -> i32 { 3 }\n";
const WRAPPER_MACRO: &str = "#[proc_macro_attribute]\npub fn wrapped_test(attr: TokenStream, item: TokenStream) -> TokenStream {\n    quote! { #[::tokio::test] #item }\n}\n";
const USER: &str = "#[crate::test]\nasync fn aliased() { assert_eq!(crate::value(), 3); }\n#[crate::tests]\nfn lookalike() {}\n#[other::test]\nfn arbitrary() {}\n";

fn alias_test_names(files: &[(&str, &str)]) -> Result<Vec<String>, String> {
    alias_test_names_with_manifest(
        files,
        Some(
            "[package]\nname='app'\nversion='0.1.0'\n[dependencies]\nmy_macros={path='../macros'}\n",
        ),
    )
}

fn alias_test_names_with_manifest(
    files: &[(&str, &str)],
    manifest: Option<&str>,
) -> Result<Vec<String>, String> {
    let root = manifest
        .map(|manifest| {
            super::super::drop_in::temp_workspace(
                "binary-test-alias",
                &[
                    ("app/Cargo.toml", manifest),
                    (
                        "macros/Cargo.toml",
                        "[package]\nname='my_macros'\nversion='0.1.0'\n[lib]\nproc-macro=true\n",
                    ),
                ],
            )
        })
        .transpose()?;
    let mut index = RustIndex::default();
    if let Some(root) = &root {
        index.member_crates = super::super::member_crates::MemberCrates::new(root);
    }
    index.package_names.insert("my_macros".to_string());
    for (file, source) in files {
        let facts = RaRustSyntaxAdapter.summarize_file(Path::new(file), source)?;
        index.insert_file(PathBuf::from(file), facts, true);
    }
    let result = normalize_index_test_styles(&mut index).map(|()| {
        index_test_names(&index)
            .into_iter()
            .map(str::to_string)
            .collect()
    });
    if let Some(root) = root {
        let _ = fs::remove_dir_all(root);
    }
    result
}

#[test]
fn crate_test_alias_to_workspace_test_wrapper_macro_is_a_test() -> Result<(), String> {
    let names = alias_test_names(&[
        ("app/src/lib.rs", ALIAS_ROOT),
        ("app/src/user.rs", USER),
        ("macros/src/lib.rs", WRAPPER_MACRO),
    ])?;
    // Only the exact `crate::test` spelling is credited: neither the
    // `crate::tests` lookalike nor an arbitrary `other::test` is.
    assert_eq!(names, ["aliased"]);
    Ok(())
}

#[test]
fn alias_to_a_foreign_crate_with_a_workspace_namesake_macro_is_not_a_test() -> Result<(), String> {
    let names = alias_test_names(&[
        (
            "app/src/lib.rs",
            "use external_macros::wrapped_test as test;\npub fn value() -> i32 { 3 }\n",
        ),
        ("app/src/user.rs", USER),
        ("macros/src/lib.rs", WRAPPER_MACRO),
    ])?;
    assert!(names.is_empty(), "foreign import credited: {names:?}");
    Ok(())
}

#[test]
fn a_test_attribute_only_in_a_string_or_comment_does_not_make_a_wrapper() -> Result<(), String> {
    let macro_source = "#[proc_macro_attribute]\npub fn wrapped_test(attr: TokenStream, item: TokenStream) -> TokenStream { item }\n// uses #[test] elsewhere\nconst HELP: &str = \"tokio::test\";\n";
    let names = alias_test_names(&[
        ("app/src/lib.rs", ALIAS_ROOT),
        ("app/src/user.rs", USER),
        ("macros/src/lib.rs", macro_source),
    ])?;
    assert!(names.is_empty(), "prose credited: {names:?}");
    Ok(())
}

#[test]
fn an_alias_split_across_lines_or_grouped_is_still_recognized() -> Result<(), String> {
    for root in [
        "use my_macros::wrapped_test as\n    test;\npub fn value() -> i32 { 3 }\n",
        "use my_macros::{wrapped_test as test};\npub fn value() -> i32 { 3 }\n",
    ] {
        let names = alias_test_names(&[
            ("app/src/lib.rs", root),
            ("app/src/user.rs", USER),
            ("macros/src/lib.rs", WRAPPER_MACRO),
        ])?;
        assert_eq!(names, ["aliased"], "root: {root}");
    }
    Ok(())
}

#[test]
fn self_test_alias_is_credited_only_in_the_aliasing_file() -> Result<(), String> {
    let root = format!("{ALIAS_ROOT}#[self::test]\nfn in_root() {{}}\n");
    let names = alias_test_names(&[
        ("app/src/lib.rs", &root),
        ("app/src/user.rs", "#[self::test]\nfn elsewhere() {}\n"),
        ("macros/src/lib.rs", WRAPPER_MACRO),
    ])?;
    assert_eq!(names, ["in_root"]);
    Ok(())
}

#[test]
fn crate_test_alias_gated_on_a_test_build_is_credited() -> Result<(), String> {
    for gate in ["#[cfg(test)]", "#[cfg(all(test, feature = \"x\"))]"] {
        let root = format!("{gate}\nuse my_macros::wrapped_test as test;\n");
        let names = alias_test_names(&[
            ("app/src/lib.rs", &root),
            ("app/src/user.rs", USER),
            ("macros/src/lib.rs", WRAPPER_MACRO),
        ])?;
        assert_eq!(names, ["aliased"], "gate {gate}");
    }
    for gate in [
        "#[cfg(not(test))]",
        "#[cfg(any(test, feature = \"x\"))]",
        "#[cfg(feature = \"x\")]",
        "#[cfg(all(not(test), feature = \"x\"))]",
        "#[cfg_attr(test, derive(Debug))]",
    ] {
        let root = format!("{gate}\nuse my_macros::wrapped_test as test;\n");
        let names = alias_test_names(&[
            ("app/src/lib.rs", &root),
            ("app/src/user.rs", USER),
            ("macros/src/lib.rs", WRAPPER_MACRO),
        ])?;
        assert!(
            names.is_empty(),
            "gate {gate} must not be credited: {names:?}"
        );
    }
    Ok(())
}

#[test]
fn crate_test_stays_a_non_test_without_a_resolvable_wrapper() -> Result<(), String> {
    let cases: [(&str, Vec<(&str, &str)>); 6] = [
        (
            "no alias at the crate root",
            vec![
                ("app/src/lib.rs", "pub fn value() -> i32 { 3 }\n"),
                ("app/src/user.rs", USER),
                ("macros/src/lib.rs", WRAPPER_MACRO),
            ],
        ),
        (
            "alias target is not in the analyzed workspace",
            vec![("app/src/lib.rs", ALIAS_ROOT), ("app/src/user.rs", USER)],
        ),
        (
            "macro never names a test attribute",
            vec![
                ("app/src/lib.rs", ALIAS_ROOT),
                ("app/src/user.rs", USER),
                (
                    "macros/src/lib.rs",
                    "#[proc_macro_attribute]\npub fn wrapped_test(a: TokenStream, i: TokenStream) -> TokenStream {\n    // tokio::test is only mentioned in a comment\n    i\n}\n",
                ),
            ],
        ),
        (
            "alias is cfg-gated",
            vec![
                (
                    "app/src/lib.rs",
                    "#[cfg(feature = \"x\")]\nuse my_macros::wrapped_test as test;\n",
                ),
                ("app/src/user.rs", USER),
                ("macros/src/lib.rs", WRAPPER_MACRO),
            ],
        ),
        (
            "alias target is a plain fn, not a proc-macro attribute",
            vec![
                ("app/src/lib.rs", ALIAS_ROOT),
                ("app/src/user.rs", USER),
                (
                    "macros/src/lib.rs",
                    "pub fn wrapped_test() { let _ = \"tokio::test\"; }\n",
                ),
            ],
        ),
        (
            "two proc-macro candidates share the aliased name",
            vec![
                ("app/src/lib.rs", ALIAS_ROOT),
                ("app/src/user.rs", USER),
                ("macros/src/lib.rs", WRAPPER_MACRO),
                ("other/src/lib.rs", WRAPPER_MACRO),
            ],
        ),
    ];
    for (label, files) in cases {
        let names = alias_test_names(&files)?;
        assert!(
            names.is_empty(),
            "{label}: crate::test must not be credited, got {names:?}"
        );
    }
    Ok(())
}

#[test]
fn binary_root_alias_uses_its_own_import() -> Result<(), String> {
    let binary = format!("{ALIAS_ROOT}{USER}");
    let names = alias_test_names(&[
        ("app/src/lib.rs", "pub fn library() {}"),
        ("app/src/main.rs", "fn main() {}"),
        ("app/src/bin/worker.rs", &binary),
        ("macros/src/lib.rs", WRAPPER_MACRO),
    ])?;
    assert_eq!(names, ["aliased"]);
    Ok(())
}

#[test]
fn binary_root_alias_refuses_a_namesake_registry_dependency() -> Result<(), String> {
    let binary = format!("{ALIAS_ROOT}{USER}");
    for dependency in ["my_macros='1'", "my_macros={path='../foreign'}", ""] {
        let manifest = format!(
            "[package]\nname='app'\nversion='0.1.0'\nedition='2021'\n[dependencies]\n{dependency}\n"
        );
        let names = alias_test_names_with_manifest(
            &[
                ("app/src/bin/worker.rs", &binary),
                ("macros/src/lib.rs", WRAPPER_MACRO),
            ],
            Some(&manifest),
        )?;
        assert!(
            names.is_empty(),
            "foreign dependency {dependency} credited: {names:?}"
        );
    }
    Ok(())
}

#[test]
fn binary_root_alias_refuses_unresolved_intermediate_paths() -> Result<(), String> {
    for import in [
        "use my_macros::missing::wrapped_test as test;\n",
        "use my_macros::{missing::wrapped_test as test};\n",
    ] {
        let binary = format!("{import}{USER}");
        let names = alias_test_names(&[
            ("app/src/bin/worker.rs", &binary),
            ("macros/src/lib.rs", WRAPPER_MACRO),
        ])?;
        assert!(
            names.is_empty(),
            "unresolved path {import} credited: {names:?}"
        );
    }
    let binary = format!("use my_macros::{{wrapped_test as test}};\n{USER}");
    let names = alias_test_names(&[
        ("app/src/bin/worker.rs", &binary),
        ("macros/src/lib.rs", WRAPPER_MACRO),
    ])?;
    assert_eq!(
        names,
        ["aliased"],
        "direct grouped import remains supported"
    );
    Ok(())
}

#[test]
fn binary_root_alias_never_borrows_a_library_or_sibling_binding() -> Result<(), String> {
    for import in ["", "use external_macros::wrapped_test as test;\n"] {
        let binary = format!("{import}{USER}");
        let names = alias_test_names(&[
            ("app/src/lib.rs", ALIAS_ROOT),
            ("app/src/bin/sibling.rs", ALIAS_ROOT),
            ("app/src/bin/worker.rs", &binary),
            ("macros/src/lib.rs", WRAPPER_MACRO),
        ])?;
        assert!(names.is_empty(), "unrelated binding credited: {names:?}");
    }
    Ok(())
}

#[test]
fn binary_root_alias_preserves_cfg_and_ambiguity_refusals() -> Result<(), String> {
    for (import, expected) in [
        ("#[cfg(test)]\nuse my_macros::wrapped_test as test;\n", true),
        (
            "#[cfg(not(test))]\nuse my_macros::wrapped_test as test;\n",
            false,
        ),
        (
            "#[cfg(feature = \"x\")]\nuse my_macros::wrapped_test as test;\n",
            false,
        ),
        (
            "use my_macros::{wrapped_test as test, other as test};\n",
            false,
        ),
    ] {
        let binary = format!("{import}{USER}");
        let names = alias_test_names(&[
            ("app/src/bin/worker.rs", &binary),
            ("macros/src/lib.rs", WRAPPER_MACRO),
        ])?;
        assert_eq!(names == ["aliased"], expected, "import {import}: {names:?}");
        if !expected {
            assert!(names.is_empty());
        }
    }
    let binary = format!("{ALIAS_ROOT}{USER}");
    let names = alias_test_names(&[
        ("app/src/bin/worker.rs", &binary),
        ("macros/src/lib.rs", WRAPPER_MACRO),
        ("other/src/lib.rs", WRAPPER_MACRO),
    ])?;
    assert!(names.is_empty(), "ambiguous macro credited: {names:?}");
    Ok(())
}

#[test]
fn binary_root_alias_does_not_guess_a_nested_binary_helpers_root() -> Result<(), String> {
    let names = alias_test_names(&[
        ("app/src/lib.rs", ALIAS_ROOT),
        ("app/src/bin/worker/helper.rs", USER),
        ("macros/src/lib.rs", WRAPPER_MACRO),
    ])?;
    assert!(names.is_empty(), "unresolved root credited: {names:?}");
    Ok(())
}

#[test]
fn binary_root_alias_requires_manifest_authority_and_automatic_targets() -> Result<(), String> {
    let binary = format!("{ALIAS_ROOT}{USER}");
    for manifest in [
        None,
        Some("[package]\nname='app'\nversion='0.1.0'\nautobins=false\n"),
        Some("[package]\nname='app'\nversion='0.1.0'\nedition='2015'\n[[bin]]\nname='app'\n"),
        Some("[package]\nname='app'\nversion='0.1.0'\n[lib]\nname='app'\n"),
        Some("[package]\nname='app'\nversion='0.1.0'\nedition.workspace=true\n"),
    ] {
        // Keep dependency binding valid so each negative case exercises
        // target authority rather than failing earlier on dependency lookup.
        let label = format!("{manifest:?}");
        let manifest = manifest
            .map(|text| format!("{text}\n[dependencies]\nmy_macros={{path='../macros'}}\n"));
        let names = alias_test_names_with_manifest(
            &[
                ("app/src/bin/worker.rs", &binary),
                ("macros/src/lib.rs", WRAPPER_MACRO),
            ],
            manifest.as_deref(),
        )?;
        assert!(
            names.is_empty(),
            "unconfirmed binary root credited for manifest {label}: {names:?}"
        );
    }
    for manifest in [
        "[package]\nname='app'\nversion='0.1.0'\nedition='2018'\n[[bin]]\nname='app'\n[dependencies]\nmy_macros={path='../macros'}\n",
        "[package]\nname='app'\nversion='0.1.0'\nedition='2015'\nautobins=true\n[[bin]]\nname='app'\n[dependencies]\nmy_macros={path='../macros'}\n",
    ] {
        let names = alias_test_names_with_manifest(
            &[
                ("app/src/bin/worker.rs", &binary),
                ("macros/src/lib.rs", WRAPPER_MACRO),
            ],
            Some(manifest),
        )?;
        assert_eq!(names, ["aliased"], "manifest {manifest}");
    }
    Ok(())
}

#[test]
fn binary_root_alias_refuses_shadowed_prefixes_and_alternate_module_readings() -> Result<(), String>
{
    for extra in [
        "mod my_macros {}",
        "mod r#my_macros {}",
        "use external_macros as my_macros;",
        "use external_macros as r#my_macros;",
        "use external_macros::*;",
        "extern crate external_macros as my_macros;",
        "extern crate external_macros as r#my_macros;",
        "make_bindings!();",
    ] {
        let binary = format!("{extra}\n{ALIAS_ROOT}{USER}");
        let names = alias_test_names(&[
            ("app/src/bin/worker.rs", &binary),
            ("macros/src/lib.rs", WRAPPER_MACRO),
        ])?;
        assert!(names.is_empty(), "shadow {extra} credited: {names:?}");
    }
    let binary = format!("{ALIAS_ROOT}{USER}");
    for library in [
        "#[path=\"bin/worker.rs\"] mod worker;",
        "mod nested { #[path=\"../bin/worker.rs\"] mod worker; }",
        "include!(\"bin/worker.rs\");",
        "include!(concat!(env!(\"OUT_DIR\"), \"/generated.rs\"));",
    ] {
        let names = alias_test_names(&[
            ("app/src/lib.rs", library),
            ("app/src/bin/worker.rs", &binary),
            ("macros/src/lib.rs", WRAPPER_MACRO),
        ])?;
        assert!(
            names.is_empty(),
            "alternate reading {library} credited: {names:?}"
        );
    }
    Ok(())
}

#[test]
fn cfg_attr_test_beside_ignore_or_should_panic_does_not_define_a_test() {
    // `gap_admission` reads only literal `#[ignore]` / `#[should_panic]`, so a
    // sibling introduced by `cfg_attr` must not turn the function into a live
    // test fact that counts as a discriminator.
    assert!(attributes_define_test(["#[cfg_attr(all(), test)]"]));
    for attribute in [
        "#[cfg_attr(all(), test, ignore)]",
        "#[cfg_attr(all(), ignore, test)]",
        "#[cfg_attr(all(), test, should_panic)]",
        "#[cfg_attr(all(), should_panic, test)]",
    ] {
        assert!(!attributes_define_test([attribute]), "{attribute}");
    }
}

#[test]
fn syntax_adapter_does_not_make_cfg_attr_test_beside_ignore_a_test_fact() -> Result<(), String> {
    let source = "#[cfg_attr(all(), test, ignore)]\nfn ignored() { assert!(true); }\n\n\
                  #[cfg_attr(all(), test, should_panic)]\nfn panics() { assert!(true); }\n\n\
                  #[cfg_attr(all(), test)]\nfn plain() { assert!(true); }\n";
    let adapter = RaRustSyntaxAdapter;
    let mut facts = adapter.summarize_file(Path::new("src/lib.rs"), source)?;
    normalize_file_test_styles(&mut facts)?;
    assert_eq!(test_names(&facts), ["plain"]);
    Ok(())
}

#[test]
fn proof_harness_attribute_paths_are_exact_and_never_tests() {
    for attribute in [
        "#[kani::proof]",
        "#[::kani::proof]",
        "#[kani :: proof]",
        "#[kani::proof_for_contract(limit)]",
        "#[cfg_attr(kani, kani::proof)]",
        "#[cfg_attr(kani, kani::proof, kani::unwind(3))]",
        "#[cfg_attr(kani, kani::unwind(3), kani::proof)]",
    ] {
        assert!(
            attributes_define_proof_harness([attribute]),
            "should be a proof harness: {attribute}"
        );
        assert!(
            !attributes_define_test([attribute]),
            "a proof harness is never a test: {attribute}"
        );
    }
    for attribute in [
        "#[my::kani::proof]",
        "#[proof]",
        "#[kani::proofs]",
        "#[kani::unwind(3)]",
        "#[kani::proof_for_contract_extra]",
        "#[cfg_attr(kani, kani::unwind(3))]",
        "#[cfg_attr(kani, doc = \"kani::proof\")]",
        "#[cfg_attr(kani::proof, derive(Debug))]",
        "#[cfg(kani)]",
        "#[test]",
    ] {
        assert!(
            !attributes_define_proof_harness([attribute]),
            "should not be a proof harness: {attribute}"
        );
    }
    assert!(
        BUILT_IN_TEST_ATTRIBUTE_PATHS
            .iter()
            .all(|path| !PROOF_HARNESS_ATTRIBUTE_PATHS.contains(path)),
        "proof-harness paths must stay out of the executable-test list"
    );
}

#[test]
fn mutants_skip_attribute_path_is_exact_and_admits_cfg_attr() {
    for attribute in [
        "#[mutants::skip]",
        "#[::mutants::skip]",
        "#[mutants :: skip]",
        "#[cfg_attr(test, mutants::skip)]",
        "#[cfg_attr(test, ::mutants::skip)]",
        "#[cfg_attr(test, inline, :: mutants :: skip)]",
        "#[cfg_attr(not(test), mutants::skip)]",
        "#[cfg_attr(feature = \"slow\", mutants::skip)]",
        "#[cfg_attr(all(test, feature = \"a,b\"), inline, mutants::skip)]",
    ] {
        assert!(
            attributes_define_mutants_skip([attribute]),
            "should be a mutants skip: {attribute}"
        );
        assert!(
            !attributes_define_test([attribute]),
            "a mutants skip is never a test: {attribute}"
        );
    }
    for attribute in [
        "#[inline]",
        "#[my::mutants::skip]",
        "#[cfg_attr(test, my::mutants::skip)]",
        "#[cfg_attr(test, ::my::mutants::skip)]",
        "#[cfg_attr(test, ::::mutants::skip)]",
        "#[skip]",
        "#[mutants::skipped]",
        "#[mutants::exclude]",
        "#[cfg_attr(test, inline)]",
        "#[cfg_attr(mutants::skip, inline)]",
        "#[cfg_attr(feature = \"x, mutants::skip\", inline)]",
        "#[doc = \"mutants::skip\"]",
        "#[cfg(test)]",
        "#[test]",
    ] {
        assert!(
            !attributes_define_mutants_skip([attribute]),
            "should not be a mutants skip: {attribute}"
        );
    }
}

/// Devin on #13874: string contents are opaque however the literal is
/// spelled. A raw, byte or escaped-quote literal that merely mentions
/// `mutants::skip` must not withhold the owner's findings, and an attribute
/// that does not parse cleanly is never a skip (fail closed).
#[test]
fn mutants_skip_ignores_paths_spelled_inside_any_string_literal() {
    for attribute in [
        r##"#[cfg_attr(test, doc = r#"note ", mutants::skip, " text"#)]"##,
        r###"#[cfg_attr(test, doc = r##"a "#, mutants::skip, "# b"##)]"###,
        r##"#[cfg_attr(test, doc = r"x \", mutants::skip, \" y")]"##,
        r##"#[cfg_attr(test, doc = br#"x ", mutants::skip, " y"#)]"##,
        r#"#[cfg_attr(test, doc = b"x \", mutants::skip, \" y")]"#,
        r#"#[cfg_attr(test, doc = "x \", mutants::skip, \" y")]"#,
        // Unterminated raw literal: unparseable, so never a skip.
        r##"#[cfg_attr(test, doc = r#"x", mutants::skip)]"##,
        // More than one attribute in the text.
        "#[cfg_attr(test, inline)] #[cfg_attr(test, mutants::skip)]",
        // Introduced as a key, not as an attribute path.
        "#[cfg_attr(test, mutants::skip = \"yes\")]",
    ] {
        assert!(
            !attributes_define_mutants_skip([attribute]),
            "should not be a mutants skip: {attribute}"
        );
    }
    for attribute in [
        r##"#[cfg_attr(test, doc = r#"note "quoted""#, mutants::skip)]"##,
        r#"#[cfg_attr(test, doc = br"bytes", mutants::skip)]"#,
        r#"#[cfg_attr(test, doc = "esc \" quote", mutants::skip)]"#,
    ] {
        assert!(
            attributes_define_mutants_skip([attribute]),
            "should be a mutants skip: {attribute}"
        );
    }
}

/// The identity maps are hash maps whose hash skips the body. Two functions
/// that differ only in body must still be two entries, and a path spelled
/// with a redundant separator must still find its entry, as the ordered map
/// keyed on `Path` did.
#[test]
fn function_keys_that_differ_only_in_body_stay_distinct_in_a_hash_map() {
    let key = |file: &'static str, body: &'static str| FunctionKey {
        file: Path::new(file),
        start_line: 3,
        end_line: 5,
        name: "pins_value",
        body,
    };
    let mut roles = std::collections::HashMap::new();
    roles.insert(key("src/lib.rs", "{ 1 }"), 1);
    roles.insert(key("src/lib.rs", "{ 2 }"), 2);
    assert_eq!(roles.len(), 2);
    assert_eq!(roles.get(&key("src/lib.rs", "{ 1 }")), Some(&1));
    assert_eq!(roles.get(&key("src//lib.rs", "{ 2 }")), Some(&2));
    assert_eq!(roles.get(&key("src/lib.rs", "{ 3 }")), None);
    assert_eq!(roles.get(&key("src/main.rs", "{ 1 }")), None);
}

/// #21723: the diff pipeline extends its admission core with the admitted
/// dependents and once reran every pass over the already processed index. A test
/// whose body an earlier run rewrote (a renamed import's call, a credited
/// assertion macro) must still be listed, as in a fresh build of the same
/// files.
#[test]
fn a_rerun_over_a_processed_index_keeps_tests_whose_bodies_were_rewritten() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-rerun-test-order-{}",
        crate::testing::unique_temp_suffix()
    ));
    let outcome = rerun_over_a_processed_index(&root);
    let _ = std::fs::remove_dir_all(&root);
    outcome
}

fn rerun_over_a_processed_index(root: &std::path::Path) -> Result<(), String> {
    let write = |path: &str, text: &str| -> Result<(), String> {
        let path = root.join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(path, text).map_err(|error| error.to_string())
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"scope_a\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    write(
        "src/lib.rs",
        "pub fn gauge(x: u32) -> bool {\n    x > 10\n}\n",
    )?;
    write(
        "tests/renamed.rs",
        "use scope_a::gauge as g;\n\n#[test]\nfn renamed() {\n    assert_eq!(g(10), false);\n}\n",
    )?;
    write(
        "tests/wrapped.rs",
        "macro_rules! check {\n    ($a:expr, $b:expr) => {\n        assert_eq!($a, $b)\n    };\n}\n\n#[test]\nfn wrapped() {\n    check!(scope_a::gauge(10), false);\n}\n",
    )?;
    write(
        "tests/plain.rs",
        "#[test]\nfn plain() {\n    assert!(!scope_a::gauge(1));\n}\n",
    )?;
    write("src/leaf.rs", "pub fn leaf() -> u32 {\n    1\n}\n")?;
    let load = |paths: &[&str]| -> Result<Vec<(std::path::PathBuf, Vec<u8>)>, String> {
        paths
            .iter()
            .map(|path| {
                std::fs::read(root.join(path))
                    .map(|bytes| (std::path::PathBuf::from(path), bytes))
                    .map_err(|error| error.to_string())
            })
            .collect()
    };
    let core = [
        "src/lib.rs",
        "tests/plain.rs",
        "tests/renamed.rs",
        "tests/wrapped.rs",
    ];
    let all = [
        "src/leaf.rs",
        "src/lib.rs",
        "tests/plain.rs",
        "tests/renamed.rs",
        "tests/wrapped.rs",
    ];
    let cached = crate::analysis::facts::build_extensible_analysis_index_from_loaded_files(
        root,
        &load(&core)?,
        &[],
    )?;
    let target = load(&all)?;
    let (reused, fallbacks) =
        crate::analysis::facts::index_build_probe::observe_rebase_fallbacks(|| {
            crate::analysis::facts::reuse_cached_index_in_run(cached, root, &target, &[])
        });
    let reused = reused?;
    assert_eq!(fallbacks, 0, "the core was extended, not rebuilt");
    let fresh =
        crate::analysis::facts::build_analysis_index_from_loaded_files(root, &load(&all)?, &[])?;
    let listed = |index: &RustIndex| {
        index
            .tests()
            .iter()
            .map(|test| {
                (
                    test.name.clone(),
                    test.body.to_string(),
                    test.assertions.len(),
                )
            })
            .collect::<Vec<_>>()
    };
    let fresh_tests = listed(&fresh.index);
    // Premises: both rewrites happened, so each test's body differs from its
    // function's.
    assert!(
        fresh_tests
            .iter()
            .any(|(name, body, _)| name == "renamed" && body.contains("gauge(10)")),
        "premise: the renamed import's call was rewritten: {fresh_tests:?}"
    );
    assert!(
        fresh_tests
            .iter()
            .any(|(name, body, assertions)| name == "wrapped"
                && *assertions == 1
                && body.contains("assert_eq!(scope_a::gauge(10), false)")),
        "premise: the local macro's call was expanded and credited once: {fresh_tests:?}"
    );
    assert_eq!(
        fresh_tests
            .iter()
            .map(|test| test.0.as_str())
            .collect::<Vec<_>>(),
        ["plain", "renamed", "wrapped"]
    );
    assert_eq!(listed(&reused.index), fresh_tests);
    // A core without its parsed copy is not extended: fresh build.
    let mut bare = crate::analysis::facts::build_extensible_analysis_index_from_loaded_files(
        root,
        &load(&core)?,
        &[],
    )?;
    bare.unprocessed = None;
    let (rebuilt, fallbacks) =
        crate::analysis::facts::index_build_probe::observe_rebase_fallbacks(|| {
            crate::analysis::facts::reuse_cached_index_in_run(bare, root, &target, &[])
        });
    let rebuilt = rebuilt?;
    assert_eq!(fallbacks, 1);
    assert_eq!(listed(&rebuilt.index), fresh_tests);
    Ok(())
}
