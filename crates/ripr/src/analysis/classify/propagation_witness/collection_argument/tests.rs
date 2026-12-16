#![cfg(not(ripr_lib_test_skip = "analysis::classify::propagation_witness"))]
use super::*;
use crate::analysis::classify::{OwnerPinSyntax, WithheldMacroBindings};
use crate::analysis::facts::build_index;
use std::path::{Path, PathBuf};

#[test]
fn field_argument_observer_retains_withheld_macro_authority() -> Result<(), String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/collection_argument_tuple/input");
    let index = build_index(&root, &[PathBuf::from("src/lib.rs")])?;
    let owner = index
        .functions()
        .iter()
        .find(|f| f.name == "add")
        .ok_or("owner")?;
    let test = index.tests().first().ok_or("test")?;
    let assertion = test.assertions.first().ok_or("assertion")?;
    assert!(assertion_observes_collection_argument(
        "v",
        owner,
        &index,
        test,
        assertion,
        &OwnerPinSyntax::default(),
        None
    ));
    for name in ["assert_eq", "vec"] {
        let mut withheld = WithheldMacroBindings::default();
        withheld.absorb(
            Path::new("dep/src/lib.rs"),
            &format!("#[macro_export] macro_rules! {name} {{ ($($t:tt)*) => {{}}; }}"),
            index.macro_scope_crates(),
            &index.drop_in_manifests,
        );
        let syntax = OwnerPinSyntax::default().with_withheld(withheld);
        assert!(
            !assertion_observes_collection_argument(
                "v", owner, &index, test, assertion, &syntax, None
            ),
            "a withheld {name} binding cannot be replaced by a fresh syntax authority"
        );
    }
    Ok(())
}

struct ProjectionFixtureRoot(PathBuf);

impl Drop for ProjectionFixtureRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn assert_projection_case(
    named: bool,
    assertion_text: &str,
    expected: bool,
    expected_owner_parses: usize,
) -> Result<(), String> {
    let template = if named {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/collection_argument_named/input/src/lib.rs"
        ))
    } else {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/collection_argument_tuple/input/src/lib.rs"
        ))
    };
    let original = if named {
        "assert_eq!(b.items, vec![11]);"
    } else {
        "assert_eq!(b.0, vec![11]);"
    };
    assert_eq!(template.matches(original).count(), 1);
    let source = template.replace(original, assertion_text);
    let root = ProjectionFixtureRoot(crate::analysis::facts::drop_in::temp_workspace(
        "projection-shape",
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"projection-shape\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
            ),
            ("src/lib.rs", &source),
        ],
    )?);
    let index = build_index(&root.0, &[PathBuf::from("src/lib.rs")])?;
    let owner = index
        .functions()
        .iter()
        .find(|f| f.name == "add")
        .ok_or("owner")?;
    let test = index.tests().first().ok_or("test")?;
    let assertion = test.assertions.first().ok_or("assertion")?;
    assert_eq!(
        compact(&assertion.text).trim_end_matches(';'),
        compact(assertion_text).trim_end_matches(';')
    );
    let syntax = OwnerPinSyntax::default();
    // These are the exact unchanged gates before the reordered block.
    // A rejected admission must not manufacture a zero-parser-cost pass.
    assert!(
        syntax.admits(test, assertion, &index),
        "assertion authority: {assertion_text}"
    );
    assert!(
        syntax.targeted_macro_binding_is_unambiguous(test, assertion.line, "vec", &index),
        "vec authority: {assertion_text}"
    );
    let before = COLLECTION_OWNER_PARSES.with(std::cell::Cell::get);
    assert_eq!(
        assertion_observes_collection_argument("v", owner, &index, test, assertion, &syntax, None),
        expected,
        "full observer: {assertion_text}"
    );
    assert_eq!(
        COLLECTION_OWNER_PARSES.with(std::cell::Cell::get) - before,
        expected_owner_parses,
        "actual owner parse invocations: {assertion_text}"
    );
    Ok(())
}

#[test]
fn projection_shape_rejects_admitted_non_candidates_before_owner_parse() -> Result<(), String> {
    for assertion in [
        "assert_eq!(11, 11);",
        "assert_eq!(b.0, [11]);",
        "assert_eq!(b.0, expected);",
        "assert_eq!(b.0.clone(), vec![11]);",
        "assert_eq!((b.0), vec![11]);",
        "assert_eq!(b.0, vec![x]);",
        "assert_eq!(b.0, vec![11u32]);",
    ] {
        assert_projection_case(false, assertion, false, 0)?;
    }
    Ok(())
}

#[test]
fn projection_shape_preserves_full_named_and_tuple_observers() -> Result<(), String> {
    assert_projection_case(false, "assert_eq!(b.0, vec![11]);", true, 1)?;
    assert_projection_case(true, "assert_eq!(b.items, vec![11]);", true, 1)?;
    assert_projection_case(
        false,
        "assert_eq!(b.0, vec![11], \"literal vector\");",
        true,
        1,
    )?;
    Ok(())
}

#[test]
fn projection_shape_does_not_replace_full_binding_admission() -> Result<(), String> {
    assert_projection_case(false, "assert_eq!(other.0, vec![11]);", false, 1)
}

/// #18369: the `vec!` literal may come first; the projection is the other
/// operand. Two literals, a binding, or another receiver still project
/// nothing.
#[test]
fn projection_shape_reads_an_expected_first_vec_literal() -> Result<(), String> {
    assert_projection_case(false, "assert_eq!(vec![11], b.0);", true, 1)?;
    assert_projection_case(true, "assert_eq!(vec![11], b.items);", true, 1)?;
    assert_projection_case(false, "assert_eq!(vec![11], other.0);", false, 1)?;
    for assertion in [
        "assert_eq!(vec![11], vec![11]);",
        "assert_eq!(expected, b.0);",
        "assert_eq!(vec![x], b.0);",
    ] {
        assert_projection_case(false, assertion, false, 0)?;
    }
    Ok(())
}
