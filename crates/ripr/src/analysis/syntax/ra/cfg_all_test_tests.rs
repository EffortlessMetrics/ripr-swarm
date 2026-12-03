use super::{RaRustSyntaxAdapter, RustSyntaxAdapter};
use crate::analysis::facts::FunctionSourceRole;
use crate::analysis::facts::cfg_predicates::{
    CfgTestRequirement, attribute_requires_test, classify_attribute,
};
use std::fs;
use std::path::PathBuf;

fn temp_dir(name: &str) -> Result<PathBuf, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("ripr-{name}-{stamp}"));
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    Ok(dir)
}

fn write_manifest(root: &std::path::Path) -> Result<(), String> {
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]
name='test'
version='0.1.0'
edition='2024'
",
    )
    .map_err(|error| error.to_string())
}

#[test]
fn cfg_test_predicate_is_order_insensitive_and_token_safe() {
    // The producer no longer carries its own token matching; this table
    // pins the shared cfg-predicate authority (#3530) at the spellings
    // this producer's modules present. Reverting the producer to a
    // drifted local matcher fails the nested-conjunct integration test
    // below.
    let requires_test = [
        "#[cfg(test)]",
        "#[ cfg ( test ) ]",
        "#[cfg(all(test, feature = \"slow\"))]",
        "#[cfg(all(feature = \"slow\", test))]",
        "#[cfg(all(unix, test, feature = r#\"slow,test\"#))]",
        "#[cfg(all(unix, all(test, feature = \"slow\")))]",
    ];
    for spelling in requires_test {
        assert!(
            attribute_requires_test(spelling),
            "top-level or nested test conjunct must require test cfg: {spelling}"
        );
    }

    let not_requires_test = [
        (
            "#[cfg(any(test, feature = \"slow\"))]",
            CfgTestRequirement::MayIncludeTest,
        ),
        ("#[cfg(not(test))]", CfgTestRequirement::IndependentOfTest),
        (
            "#[cfg(all(any(test, feature = \"slow\"), unix))]",
            CfgTestRequirement::MayIncludeTest,
        ),
        (
            "#[cfg(all(feature = \"slow,test\", unix))]",
            CfgTestRequirement::IndependentOfTest,
        ),
        (
            "#[cfg(target_os = \"test\")]",
            CfgTestRequirement::IndependentOfTest,
        ),
    ];
    for (spelling, expected) in not_requires_test {
        assert_eq!(
            classify_attribute(spelling),
            expected,
            "alternative, negated, nested, or literal test token must stay production: {spelling}"
        );
    }
}

#[test]
fn cfg_all_test_module_members_carry_evidence_role() -> Result<(), String> {
    // A direct `test` conjunct makes the module harness-only regardless of
    // conjunct order. Trivia and literals cannot manufacture a conjunct;
    // alternatives, negation, and nested alternatives stay production.
    let root = temp_dir("ra_cfg_all_test")?;
    fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    write_manifest(&root)?;
    fs::write(
        root.join("src/lib.rs"),
        "pub fn production_control() -> i32 { 1 }\n\n#[cfg(all(test, feature = \"slow\"))]\nmod test_first {\n    fn helper_test_first() -> i32 { production_control() }\n}\n\n#[cfg(all(feature = \"slow\", test))]\nmod test_second {\n    fn helper_test_second() -> i32 { production_control() }\n}\n\n#[cfg(all(feature = \"slow\" /* fake ,test, */, test))]\nmod commented_test {\n    fn helper_commented_test() -> i32 { production_control() }\n}\n\n#[cfg(any(test, feature = \"slow\"))]\nmod any_control {\n    pub fn any_shape() -> i32 { 2 }\n}\n\n#[cfg(all(any(test, feature = \"slow\"), unix))]\nmod nested_any_control {\n    pub fn nested_any_shape() -> i32 { 3 }\n}\n\n#[cfg(all(feature = \"slow,test\", unix))]\nmod string_control {\n    pub fn string_content_shape() -> i32 { 4 }\n}\n\n#[cfg(all(feature = r#\"slow,test\"#, unix))]\nmod raw_string_control {\n    pub fn raw_string_content_shape() -> i32 { 5 }\n}\n\n#[cfg(all(feature = \"slow\" /*,test,*/, unix))]\nmod comment_control {\n    pub fn comment_content_shape() -> i32 { 6 }\n}\n\n#[cfg(not(test))]\nmod prod_only {\n    pub fn production_shape() -> i32 { 7 }\n}\n",
    )
    .map_err(|error| error.to_string())?;
    let facts = RaRustSyntaxAdapter
        .summarize_file(
            &root.join("src/lib.rs"),
            &fs::read_to_string(root.join("src/lib.rs")).map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())?;

    for name in [
        "helper_test_first",
        "helper_test_second",
        "helper_commented_test",
    ] {
        let function = facts
            .functions
            .iter()
            .find(|function| function.name == name)
            .ok_or_else(|| format!("{name} missing from facts"))?;
        assert!(
            function.source_role == FunctionSourceRole::CfgTestModule,
            "{name} must carry the evidence-only cfg-test-module role"
        );
    }

    for name in [
        "any_shape",
        "nested_any_shape",
        "string_content_shape",
        "raw_string_content_shape",
        "comment_content_shape",
        "production_shape",
    ] {
        let function = facts
            .functions
            .iter()
            .find(|function| function.name == name)
            .ok_or_else(|| format!("{name} missing from facts"))?;
        assert!(
            !function.source_role.is_evidence_role(),
            "{name} must stay production role"
        );
    }
    Ok(())
}

#[test]
fn cfg_nested_all_and_cfg_attr_predicates_follow_the_shared_authority() -> Result<(), String> {
    // #3530: the producer consumes `facts::cfg_predicates`, so a nested
    // `all(test, ...)` conjunction earns the evidence role (a drifted
    // local matcher without structural nesting would fail this), while
    // `cfg_attr` introductions never promote an item to test-only.
    let root = temp_dir("ra_cfg_predicates_authority")?;
    fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    write_manifest(&root)?;
    let source = "\
pub fn production_control() -> i32 { 1 }

#[cfg(all(unix, all(test, feature = \"slow\")))]
mod nested_gate {
    fn nested_all_helper() -> i32 { production_control() }
}

#[cfg_attr(feature = \"internal-tests\", cfg(test))]
mod conditional_gate {
    fn cfg_attr_conditional_helper() -> i32 { production_control() }
}

#[cfg_attr(test, allow(dead_code))]
fn production_with_conditional_lint() -> i32 { 2 }
";
    fs::write(root.join("src/lib.rs"), source).map_err(|error| error.to_string())?;
    let facts = RaRustSyntaxAdapter
        .summarize_file(
            &root.join("src/lib.rs"),
            &fs::read_to_string(root.join("src/lib.rs")).map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())?;

    let nested_all_helper = facts
        .functions
        .iter()
        .find(|function| function.name == "nested_all_helper")
        .ok_or("nested_all_helper missing from facts")?;
    assert!(
        nested_all_helper.source_role == FunctionSourceRole::CfgTestModule,
        "a nested all(test, ...) conjunction must carry evidence role through the shared authority"
    );

    for name in [
        "cfg_attr_conditional_helper",
        "production_with_conditional_lint",
    ] {
        let function = facts
            .functions
            .iter()
            .find(|function| function.name == name)
            .ok_or_else(|| format!("{name} missing from facts"))?;
        assert!(
            !function.source_role.is_evidence_role(),
            "cfg_attr introductions must never promote {name} to test-only"
        );
    }
    assert!(
        facts.tests.is_empty(),
        "cfg-gated helpers stay evidence-role functions without executable TestFacts"
    );
    Ok(())
}
