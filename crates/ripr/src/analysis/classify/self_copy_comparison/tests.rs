#![cfg(not(ripr_lib_test_skip = "analysis::classify::self_copy_comparison"))]
use super::*;
use crate::analysis::classify::OwnerPinSyntax;
use crate::analysis::facts::build_index;
use crate::domain::{DeltaKind, Probe, ProbeFamily, ProbeId, SourceLocation};
use std::path::{Path, PathBuf};
use tempfile::TempDir;

fn fixture_probe(family: ProbeFamily, expression: &str) -> Probe {
    Probe {
        before_condition: None,
        id: ProbeId("probe:fixture".to_string()),
        location: SourceLocation::new("src/lib.rs", 3, 1),
        owner: None,
        family,
        delta: DeltaKind::Effect,
        before: None,
        after: None,
        expression: expression.to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    }
}

fn index_for_test_body(
    test_body: &str,
) -> Result<(TempDir, crate::analysis::rust_index::RustIndex), String> {
    let dir = TempDir::new().map_err(|error| error.to_string())?;
    let manifest = "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
    std::fs::write(dir.path().join("Cargo.toml"), manifest).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(dir.path().join("src")).map_err(|error| error.to_string())?;
    let source = format!(
        "pub fn add(v: &mut Vec<f64>, x: f64) {{ v.push(x / x); }}\n\
         #[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn case() {{\n{test_body}\n    }}\n}}\n"
    );
    std::fs::write(dir.path().join("src/lib.rs"), source).map_err(|error| error.to_string())?;
    let index = build_index(dir.path(), &[PathBuf::from("src/lib.rs")])?;
    Ok((dir, index))
}

fn admits_case(index: &crate::analysis::rust_index::RustIndex) -> Result<bool, String> {
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "add")
        .ok_or("add owner")?;
    let authority = SelfCopyComparisonAuthority::establish(
        &fixture_probe(ProbeFamily::SideEffect, "v.push(x / x)"),
        owner,
        index,
    )
    .ok_or("authority")?;
    let test = index.tests().first().ok_or("test")?;
    let assertion = test
        .assertions
        .iter()
        .find(|row| row.text.contains("clone"))
        .ok_or("assertion")?;
    Ok(authority.admits(test, assertion, owner, index, &OwnerPinSyntax::default()))
}

#[test]
fn non_reflexive_push_fixture_establishes_side_effect_only() -> Result<(), String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/self_comparison_float_nan_stays_weak/input");
    let index = build_index(&root, &[PathBuf::from("src/lib.rs")])?;
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "add")
        .ok_or("add owner")?;
    let side_effect = fixture_probe(ProbeFamily::SideEffect, "v.push(x / x)");
    let call_deletion = fixture_probe(ProbeFamily::CallDeletion, "v.push(x / x)");
    assert!(SelfCopyComparisonAuthority::establish(&side_effect, owner, &index).is_some());
    assert!(SelfCopyComparisonAuthority::establish(&call_deletion, owner, &index).is_none());
    assert!(admits_case(&index)?);
    Ok(())
}

#[test]
fn non_reflexive_push_rejects_owner_name_prefix_collision() -> Result<(), String> {
    let (_dir, index) = index_for_test_body(
        "        let mut bag = Vec::new();\n        other_add(&mut bag, 0.0);\n        assert_eq!(bag, bag.clone());",
    )?;
    assert!(!admits_case(&index)?);
    Ok(())
}

#[test]
fn non_reflexive_push_rejects_mut_place_suffix_collision() -> Result<(), String> {
    let (_dir, index) = index_for_test_body(
        "        let mut bag = Vec::new();\n        add(&mut bag_other, 0.0);\n        assert_eq!(bag, bag.clone());",
    )?;
    assert!(!admits_case(&index)?);
    Ok(())
}

#[test]
fn non_reflexive_push_rejects_owner_call_after_self_copy_assertion() -> Result<(), String> {
    let (_dir, index) = index_for_test_body(
        "        let mut bag = Vec::new();\n        assert_eq!(bag, bag.clone());\n        add(&mut bag, 0.0);",
    )?;
    assert!(!admits_case(&index)?);
    Ok(())
}

#[test]
fn non_reflexive_push_rejects_reflexive_division_literal() -> Result<(), String> {
    let (_dir, index) = index_for_test_body(
        "        let mut bag = Vec::new();\n        add(&mut bag, 1.0);\n        assert_eq!(bag, bag.clone());",
    )?;
    assert!(!admits_case(&index)?);
    Ok(())
}

#[test]
fn non_reflexive_push_rejects_mut_place_field_prefix_collision() -> Result<(), String> {
    let (_dir, index) = index_for_test_body(
        "        struct Bag { field: Vec<f64> }\n        let mut bag = Bag { field: Vec::new() };\n        add(&mut bag.field, 0.0);\n        assert_eq!(bag, bag.clone());",
    )?;
    assert!(!admits_case(&index)?);
    Ok(())
}

#[test]
fn non_reflexive_push_rejects_shared_ref_receiver_parameter() -> Result<(), String> {
    let dir = TempDir::new().map_err(|error| error.to_string())?;
    std::fs::write(
        dir.path().join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::create_dir_all(dir.path().join("src")).map_err(|error| error.to_string())?;
    std::fs::write(
        dir.path().join("src/lib.rs"),
        "pub fn add(v: &Vec<f64>, x: f64) { let _ = (v, x); }\n",
    )
    .map_err(|error| error.to_string())?;
    let index = build_index(dir.path(), &[PathBuf::from("src/lib.rs")])?;
    let owner = index.functions().first().ok_or("owner")?;
    let probe = fixture_probe(ProbeFamily::SideEffect, "v.push(x / x)");
    assert!(SelfCopyComparisonAuthority::establish(&probe, owner, &index).is_none());
    Ok(())
}
