#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::owner_shape"))]
use super::*;
use crate::analysis::facts::FunctionSourceRole;
use crate::analysis::rust_index::CallFact;
use crate::domain::SymbolId;
use std::path::PathBuf;

fn function(
    file: &str,
    name: &str,
    body: &str,
    is_test: bool,
    calls: Vec<&str>,
) -> FunctionSummary {
    FunctionSummary {
        id: SymbolId(format!("{file}::{name}")),
        name: name.to_string(),
        file: PathBuf::from(file),
        start_line: 1,
        end_line: 1,
        body: body.into(),
        calls: calls
            .into_iter()
            .map(|call| CallFact {
                line: 1,
                name: call.to_string(),
                text: format!("{call}()").into(),
            })
            .collect(),
        returns: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        // Fixture shorthand: `is_test` models a function carrying an
        // exact test-defining attribute versus an ordinary production
        // function.
        source_role: if is_test {
            FunctionSourceRole::TestAttribute
        } else {
            FunctionSourceRole::Production
        },
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        item: Default::default(),
        impl_context: Default::default(),
    }
}

const HAWK_SHAPED_BODY: &str = "fn assert_workspace_source_paths_are_stable(fragments: &[Fragment], expected_root: &Path) {\n    for fragment in fragments {\n        assert_eq!(\n            fragment.crate_root.as_deref(),\n            Some(expected_root),\n            \"crate reported an unexpected source root\",\n        );\n        for span in &fragment.spans {\n            assert!(\n                !span.file.contains('\\\\'),\n                \"span path keeps a native separator\",\n            );\n        }\n    }\n}\n";

#[test]
fn hawk_shaped_helper_is_assertion_shaped() -> Result<(), String> {
    let owner = function(
        "tests/fragments.rs",
        "assert_workspace_source_paths_are_stable",
        HAWK_SHAPED_BODY,
        false,
        Vec::new(),
    );
    let caller_test = function(
        "tests/fragments.rs",
        "workspace_paths_stay_stable",
        "fn workspace_paths_stay_stable() { assert_workspace_source_paths_are_stable(); }",
        true,
        vec!["assert_workspace_source_paths_are_stable"],
    );
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone(), caller_test],
        ..Default::default()
    });

    assert!(
        is_assertion_shaped_owner(&owner, &index),
        "test-called assertion helper must be assertion-shaped"
    );
    Ok(())
}

#[test]
fn production_caller_blocks_assertion_shaped_detection() -> Result<(), String> {
    let owner = function(
        "src/lib.rs",
        "check_invariants",
        "fn check_invariants(value: i32) {\n    assert!(value >= 0);\n    assert_eq!(value % 2, 0);\n}\n",
        false,
        Vec::new(),
    );
    let production_caller = function(
        "src/lib.rs",
        "validate",
        "fn validate(value: i32) {\n    check_invariants(value);\n}\n",
        false,
        vec!["check_invariants"],
    );
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone(), production_caller],
        ..Default::default()
    });

    assert!(
        !is_assertion_shaped_owner(&owner, &index),
        "a non-test caller must keep the standard guidance"
    );
    Ok(())
}

#[test]
fn non_assert_statement_blocks_dominance() -> Result<(), String> {
    let owner = function(
        "src/lib.rs",
        "load_config",
        "fn load_config(path: &Path) -> Config {\n    let text = fs::read_to_string(path).expect(\"config readable\");\n    parse_config(&text)\n}\n",
        false,
        Vec::new(),
    );
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        ..Default::default()
    });

    assert!(
        !is_assertion_shaped_owner(&owner, &index),
        "a tail `parse_config(&text)` expression is not an assertion"
    );
    Ok(())
}

#[test]
fn no_assert_family_statement_blocks_dominance() -> Result<(), String> {
    let owner = function(
        "src/lib.rs",
        "normalize",
        "fn normalize(value: i32) -> i32 {\n    let clamped = value.max(0);\n    clamped\n}\n",
        false,
        Vec::new(),
    );
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        ..Default::default()
    });

    assert!(
        !is_assertion_shaped_owner(&owner, &index),
        "zero assert-family statements is never assertion-shaped"
    );
    Ok(())
}

// #11546: one-line fn items must not read as assertion-dominated oracles.
#[test]
fn one_line_debug_assert_clamp_is_not_assertion_dominated() -> Result<(), String> {
    let body = "pub fn clamp(x: i32) -> i32 { debug_assert!(x >= 0); if x > 9 { 9 } else { x } }\n";
    assert!(
        !body_is_assertion_dominated(body),
        "debug_assert plus control/value logic on one line is not an oracle"
    );
    Ok(())
}

#[test]
fn one_line_assert_clamp_is_not_assertion_dominated() -> Result<(), String> {
    let body = "pub fn clamp(x: i32) -> i32 { assert!(x >= 0); if x > 9 { 9 } else { x } }\n";
    assert!(
        !body_is_assertion_dominated(body),
        "assert! plus control/value logic on one line is not an oracle"
    );
    Ok(())
}

#[test]
fn one_line_tail_expect_is_not_assertion_dominated() -> Result<(), String> {
    let body = "fn add_two(x: i32) -> i32 { x.checked_add(2).expect(\"overflow\") }\n";
    assert!(
        !body_is_assertion_dominated(body),
        "a tail `.expect` return is ordinary logic, not an assertion helper"
    );
    let owner = function("src/lib.rs", "add_two", body, false, Vec::new());
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        ..Default::default()
    });
    assert!(
        !is_assertion_shaped_owner(&owner, &index),
        "tail expect must not trigger the assertion-helper reframe"
    );
    Ok(())
}

#[test]
fn comment_and_string_mentions_do_not_count_as_assertions() -> Result<(), String> {
    let owner = function(
        "src/lib.rs",
        "compute",
        "fn compute(value: i32) -> i32 {\n    // assert_eq!(value, 0);\n    let label = \"assert!(ready)\";\n    let _ = label;\n    value + 1\n}\n",
        false,
        Vec::new(),
    );
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        ..Default::default()
    });

    assert!(
        !is_assertion_shaped_owner(&owner, &index),
        "comment/string mentions of assert macros must not count"
    );
    Ok(())
}

#[test]
fn inline_block_comment_assertions_do_not_count() -> Result<(), String> {
    // #3234: assertion-shaped text inside a `/* ... */` block comment
    // must not contribute assertion evidence. Before the fix this body
    // classified as assertion-shaped: the only non-declaration statement
    // the scanner saw was the commented-out assert.
    let owner = function(
        "src/lib.rs",
        "helper",
        "fn helper(value: i32) {\n    let doubled = value * 2;\n    let _ = doubled;\n    /* assert!(value >= 0); */\n}\n",
        false,
        Vec::new(),
    );
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        ..Default::default()
    });

    assert!(
        !is_assertion_shaped_owner(&owner, &index),
        "a block-commented assert must not make the owner assertion-shaped"
    );
    Ok(())
}

#[test]
fn multi_line_block_comment_assertions_do_not_count() -> Result<(), String> {
    // #3234: the comment opens and closes on lines of its own; every
    // line it spans is suppressed across the per-line boundary.
    let owner = function(
        "src/lib.rs",
        "helper",
        "fn helper(value: i32) {\n    let doubled = value * 2;\n    let _ = doubled;\n    /*\n        assert!(value >= 0);\n        assert_eq!(doubled, 4);\n    */\n}\n",
        false,
        Vec::new(),
    );
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        ..Default::default()
    });

    assert!(
        !is_assertion_shaped_owner(&owner, &index),
        "asserts inside a multi-line block comment must not count"
    );
    Ok(())
}

#[test]
fn nested_block_comment_assertions_do_not_count() -> Result<(), String> {
    // #3234: Rust block comments nest; the inner close does not end the
    // outer comment.
    let owner = function(
        "src/lib.rs",
        "helper",
        "fn helper(value: i32) {\n    let doubled = value * 2;\n    let _ = doubled;\n    /* outer /* assert!(value >= 0); */ still a comment */\n}\n",
        false,
        Vec::new(),
    );
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        ..Default::default()
    });

    assert!(
        !is_assertion_shaped_owner(&owner, &index),
        "asserts inside a nested block comment must not count"
    );
    Ok(())
}

#[test]
fn unterminated_block_comment_fails_closed() -> Result<(), String> {
    // #3234: an unterminated block comment suppresses the rest of the
    // body rather than exposing commented text as evidence.
    let owner = function(
        "src/lib.rs",
        "helper",
        "fn helper(value: i32) {\n    let _ = value;\n    /* assert!(value >= 0);\n}\n",
        false,
        Vec::new(),
    );
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        ..Default::default()
    });

    assert!(
        !is_assertion_shaped_owner(&owner, &index),
        "an unterminated block comment must not invent assertion evidence"
    );
    Ok(())
}

#[test]
fn raw_string_with_quoted_comment_opener_does_not_open_a_comment() -> Result<(), String> {
    // #3245 review: inside `r#"quote "/*"#` the embedded `"` does not
    // close a string and the `/*` is raw content, not a comment opener.
    // Without raw-string tracking the depth counter stayed open and
    // suppressed the helper's real assertions.
    let owner = function(
        "src/lib.rs",
        "assert_pattern",
        "fn assert_pattern(value: &str) {\n    let pattern = r#\"quote \"/*\"#;\n    let _ = pattern;\n    assert!(value.len() > 0);\n}\n",
        false,
        Vec::new(),
    );
    let caller_test = function(
        "tests/pattern.rs",
        "pattern_stays_detected",
        "fn pattern_stays_detected() { assert_pattern(\"x\"); }",
        true,
        vec!["assert_pattern"],
    );
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone(), caller_test],
        ..Default::default()
    });

    assert!(
        is_assertion_shaped_owner(&owner, &index),
        "a raw string containing \"/*\" must not suppress real assertions"
    );
    Ok(())
}

#[test]
fn real_assertion_adjacent_to_block_comment_still_detectable() -> Result<(), String> {
    // #3234 control: suppressing block comments must not swallow real
    // assertions on the same line.
    let owner = function(
        "src/lib.rs",
        "assert_positive",
        "fn assert_positive(value: i32) {\n    /* contract: value is a count */ assert!(value >= 0);\n}\n",
        false,
        Vec::new(),
    );
    let caller_test = function(
        "tests/helper.rs",
        "positive_stays_detected",
        "fn positive_stays_detected() { assert_positive(1); }",
        true,
        vec!["assert_positive"],
    );
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone(), caller_test],
        ..Default::default()
    });

    assert!(
        is_assertion_shaped_owner(&owner, &index),
        "a real assert next to a block comment must still count"
    );
    Ok(())
}

#[test]
fn word_boundary_keeps_my_assert_out_of_the_family() -> Result<(), String> {
    let owner = function(
        "src/lib.rs",
        "helper",
        "fn helper(value: i32) {\n    my_assert!(value > 0);\n}\n",
        false,
        Vec::new(),
    );
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        ..Default::default()
    });

    assert!(
        !is_assertion_shaped_owner(&owner, &index),
        "my_assert! is not the assert! macro"
    );
    Ok(())
}

#[test]
fn test_annotated_caller_does_not_count_as_a_non_test_caller() -> Result<(), String> {
    let owner = function(
        "src/lib.rs",
        "assert_invariants",
        "fn assert_invariants(value: i32) {\n    assert!(value >= 0);\n    assert_eq!(value % 2, 0);\n}\n",
        false,
        Vec::new(),
    );
    let test_caller = function(
        "src/lib.rs",
        "invariants_hold",
        "fn invariants_hold() {\n    assert_invariants(2);\n}\n",
        true,
        vec!["assert_invariants"],
    );
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone(), test_caller],
        ..Default::default()
    });

    assert!(
        is_assertion_shaped_owner(&owner, &index),
        "a #[test] caller is not a production caller"
    );
    Ok(())
}

#[test]
fn expect_in_let_binding_counts_as_assert_statement() -> Result<(), String> {
    let owner = function(
        "src/lib.rs",
        "assert_fragments_parse",
        "fn assert_fragments_parse(dir: &Path) {\n    for entry in fs::read_dir(dir).expect(\"fragments dir readable\") {\n        let path = entry.expect(\"entry readable\").path();\n        let text = fs::read_to_string(&path).expect(\"fragment readable\");\n        assert!(text.starts_with('{'));\n    }\n}\n",
        false,
        Vec::new(),
    );
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        ..Default::default()
    });

    assert!(
        is_assertion_shaped_owner(&owner, &index),
        "expect-based setup plus asserts stays assertion-shaped"
    );
    Ok(())
}

// Review finding (PR #2170): a single-line `if cond { side_effect(); }`
// must not merge with the following line (which would classify the merge
// as Assert) and must not hide the side effect inside the control header.
#[test]
fn control_prefix_boundary_does_not_ignore_lookalike_calls() -> Result<(), String> {
    // #2170 review: boundary-less "else"/"loop" prefixes would match
    // `elsewhere(...)` / `loopback(...)` and wrongly ignore real calls,
    // over-crediting dominance. Both lookalikes must block.
    for body in [
        "fn helper(v: i32) {\n    elsewhere(v);\n    assert!(v > 0);\n}\n",
        "fn helper(v: i32) {\n    loopback(v);\n    assert!(v > 0);\n}\n",
    ] {
        if body_is_assertion_dominated(body) {
            return Err(format!(
                "a lookalike-prefixed call must block dominance: {body}"
            ));
        }
    }
    // Real control flow still reads as control flow.
    if !body_is_assertion_dominated(
        "fn helper(v: i32) {\n    if v > 0 {\n        assert!(v > 1);\n    } else {\n        assert!(v < 10);\n    }\n}\n",
    ) {
        return Err("real if/else control flow with asserts must stay dominated".to_string());
    }
    Ok(())
}

#[test]
fn single_line_if_with_side_effect_blocks_dominance() -> Result<(), String> {
    let owner = function(
        "src/lib.rs",
        "helper",
        "fn helper(value: i32) {\n    if value > 0 { side_effect(); }\n    assert!(value > 1);\n}\n",
        false,
        Vec::new(),
    );
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        ..Default::default()
    });

    assert!(
        !is_assertion_shaped_owner(&owner, &index),
        "a side effect inside a single-line if must block the reframe"
    );
    Ok(())
}

#[test]
fn single_line_if_wrapping_only_asserts_stays_assertion_shaped() -> Result<(), String> {
    let owner = function(
        "src/lib.rs",
        "assert_positive",
        "fn assert_positive(value: i32) {\n    if value == 0 { assert_ne!(value, 0); }\n    assert!(value > 0);\n}\n",
        false,
        Vec::new(),
    );
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        ..Default::default()
    });

    assert!(
        is_assertion_shaped_owner(&owner, &index),
        "a single-line if wrapping only asserts is still an oracle"
    );
    Ok(())
}

// Review finding (PR #2170): a caller located under `tests/` counts as a
// test caller even when it is a plain helper fn without #[test]; a plain
// helper in `src/` remains a production caller and blocks the reframe.
#[test]
fn plain_helper_caller_in_test_file_does_not_block_reframe() -> Result<(), String> {
    let owner = function(
        "src/lib.rs",
        "assert_invariants",
        "fn assert_invariants(value: i32) {\n    assert!(value >= 0);\n    assert_eq!(value % 2, 0);\n}\n",
        false,
        Vec::new(),
    );
    let test_helper_caller = function(
        "tests/helpers.rs",
        "check_defaults",
        "fn check_defaults() {\n    assert_invariants(2);\n}\n",
        false,
        vec!["assert_invariants"],
    );
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone(), test_helper_caller],
        ..Default::default()
    });

    assert!(
        is_assertion_shaped_owner(&owner, &index),
        "a plain helper under tests/ is a test caller"
    );
    Ok(())
}

#[test]
fn bare_name_collision_with_same_named_function_blocks_reframe() -> Result<(), String> {
    // The spec's fail-closed claim (#2170 review): an oracle named
    // `check` and an unrelated same-named helper in another module are
    // indistinguishable by bare-name matching. The collision must BLOCK
    // the reframe — never reframe on a guessed identity.
    let owner = function(
        "src/invariants.rs",
        "check",
        "fn check(value: i32) {\n    assert!(value >= 0);\n    assert_eq!(value % 2, 0);\n}\n",
        false,
        Vec::new(),
    );
    // A production fn that calls `check(...)` — but its target is a
    // different same-named function (e.g. a local validation helper).
    let coincidental_caller = function(
        "src/handler.rs",
        "handle",
        "fn handle() {\n    check(2);\n}\n",
        false,
        vec!["check"],
    );
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone(), coincidental_caller],
        ..Default::default()
    });

    assert!(
        !is_assertion_shaped_owner(&owner, &index),
        "a bare-name collision must block the reframe (fail-closed)"
    );
    Ok(())
}

#[test]
fn plain_helper_caller_in_src_blocks_reframe() -> Result<(), String> {
    let owner = function(
        "src/lib.rs",
        "assert_invariants",
        "fn assert_invariants(value: i32) {\n    assert!(value >= 0);\n    assert_eq!(value % 2, 0);\n}\n",
        false,
        Vec::new(),
    );
    let src_helper_caller = function(
        "src/util.rs",
        "check_defaults",
        "fn check_defaults() {\n    assert_invariants(2);\n}\n",
        false,
        vec!["assert_invariants"],
    );
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone(), src_helper_caller],
        ..Default::default()
    });

    assert!(
        !is_assertion_shaped_owner(&owner, &index),
        "a plain helper in src/ is a production caller"
    );
    Ok(())
}

/// #3717: per-line stripping stays quote-balanced like the
/// whole-source variant — opening and closing delimiters survive.
#[test]
fn strip_line_preserves_closing_string_delimiter() {
    let mut block_comment_depth = 0usize;
    let mut raw_string_hashes: Option<usize> = None;
    let stripped = strip_comments_and_strings(
        "let label = \"a > b\"; // trailing",
        &mut block_comment_depth,
        &mut raw_string_hashes,
    );
    assert_eq!(
        stripped.matches('"').count(),
        2,
        "quotes unbalanced: {stripped:?}"
    );
    assert!(
        !stripped.contains("a > b"),
        "masked content leaked: {stripped:?}"
    );
    assert!(
        !stripped.contains("trailing"),
        "masked content leaked: {stripped:?}"
    );
}
