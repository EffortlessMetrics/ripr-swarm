#![cfg(not(ripr_lib_test_skip = "analysis::test_grip_evidence"))]
#![cfg(test)]

use super::{
    ExactValueVerdict, RangeChangeVisibility, exact_value_assertion_verdict_for_test,
    owner_change_visibility,
};
use crate::analysis::facts::build_index_from_loaded_files_with_cache_and_test_harnesses;
use std::path::{Path, PathBuf};

const LIB: &str = "/// Sum below the bound.\npub fn sum_to(n: u32) -> u32 {\n    (0..=n).sum()\n}\n\npub mod rival {\n    pub fn sum_to(_n: u32) -> u32 {\n        6\n    }\n}\n";

const MANIFEST: &str =
    "[package]\nname = \"ranges\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n";

fn index_with_test(test: &str) -> Result<crate::analysis::RustIndex, String> {
    let root = PathBuf::from("fixtures/file-shadow-test");
    let files = [
        (PathBuf::from("Cargo.toml"), MANIFEST.as_bytes().to_vec()),
        (PathBuf::from("src/lib.rs"), LIB.as_bytes().to_vec()),
        (PathBuf::from("tests/it.rs"), test.as_bytes().to_vec()),
    ];
    build_index_from_loaded_files_with_cache_and_test_harnesses(&root, &files, &[])
        .map(|cached| cached.index)
        .map_err(|error| format!("index builds: {error}"))
}

fn index_with_inline_lib_test(lib: &str) -> Result<crate::analysis::RustIndex, String> {
    let root = PathBuf::from("fixtures/file-shadow-inline-lib");
    let files = [
        (PathBuf::from("Cargo.toml"), MANIFEST.as_bytes().to_vec()),
        (PathBuf::from("src/lib.rs"), lib.as_bytes().to_vec()),
    ];
    build_index_from_loaded_files_with_cache_and_test_harnesses(&root, &files, &[])
        .map(|cached| cached.index)
        .map_err(|error| format!("index builds: {error}"))
}

fn owner_from_index(
    index: &crate::analysis::RustIndex,
) -> Result<crate::analysis::facts::FunctionSummary, String> {
    index
        .functions()
        .iter()
        .find(|function| {
            function.name == "sum_to" && function.file.as_path() == Path::new("src/lib.rs")
        })
        .cloned()
        .ok_or_else(|| "owner is indexed".to_string())
}

fn test_from_index(
    index: &crate::analysis::RustIndex,
) -> Result<crate::analysis::facts::TestFact, String> {
    index
        .tests()
        .iter()
        .find(|test| test.name == "pins")
        .cloned()
        .ok_or_else(|| "test is indexed".to_string())
}

#[test]
fn module_level_own_crate_glob_does_not_shadow_the_owner_fold() -> Result<(), String> {
    let test = "use ranges::*;\n\n#[test]\nfn pins() {\n    assert_eq!(sum_to(4), 10);\n}\n";
    let index = index_with_test(test)?;
    let owner = owner_from_index(&index)?;
    let fact = test_from_index(&index)?;
    let baseline = owner
        .body
        .as_str()
        .replace("    (0..=n).sum()", "    (0..n).sum()");
    assert!(matches!(
        owner_change_visibility(&owner, &baseline, &[&fact], false, Some(&index)),
        RangeChangeVisibility::ExactInputSeparates(_)
            | RangeChangeVisibility::EveryAssertedInputAgrees(_)
    ));
    Ok(())
}

#[test]
fn module_level_rival_import_shadows_the_owner_fold() -> Result<(), String> {
    let test = "use ranges::*;\nuse ranges::rival::sum_to;\n\n#[test]\nfn pins() {\n    assert_eq!(sum_to(3), 6);\n}\n";
    let index = index_with_test(test)?;
    let owner = owner_from_index(&index)?;
    let fact = test_from_index(&index)?;
    let baseline = owner
        .body
        .as_str()
        .replace("    (0..=n).sum()", "    (0..n).sum()");
    assert_eq!(
        owner_change_visibility(&owner, &baseline, &[&fact], false, Some(&index)),
        RangeChangeVisibility::NotEstablished
    );
    let oracle = "assert_eq!(sum_to(3), 6);";
    assert_eq!(
        exact_value_assertion_verdict_for_test(Some(&owner), oracle, &fact, &index),
        ExactValueVerdict::NotEvaluable
    );
    Ok(())
}

#[test]
fn module_level_local_fn_shadows_the_owner_fold() -> Result<(), String> {
    let test = "use ranges::*;\n\nfn sum_to(_n: u32) -> u32 { 6 }\n\n#[test]\nfn pins() {\n    assert_eq!(sum_to(3), 6);\n}\n";
    let index = index_with_test(test)?;
    let owner = owner_from_index(&index)?;
    let fact = test_from_index(&index)?;
    let baseline = owner
        .body
        .as_str()
        .replace("    (0..=n).sum()", "    (0..n).sum()");
    assert_eq!(
        owner_change_visibility(&owner, &baseline, &[&fact], false, Some(&index)),
        RangeChangeVisibility::NotEstablished
    );
    Ok(())
}

#[test]
fn inline_lib_test_does_not_shadow_the_owner_fold() -> Result<(), String> {
    let lib = "/// Sum below the bound.\npub fn sum_to(n: u32) -> u32 {\n    (0..=n).sum()\n}\n\n#[test]\nfn pins() {\n    assert_eq!(sum_to(4), 10);\n}\n";
    let index = index_with_inline_lib_test(lib)?;
    let owner = owner_from_index(&index)?;
    let fact = test_from_index(&index)?;
    let baseline = owner
        .body
        .as_str()
        .replace("    (0..=n).sum()", "    (0..n).sum()");
    assert!(matches!(
        owner_change_visibility(&owner, &baseline, &[&fact], false, Some(&index)),
        RangeChangeVisibility::ExactInputSeparates(_)
            | RangeChangeVisibility::InexactInputSeparates(_)
    ));
    Ok(())
}

#[test]
fn nested_module_fn_of_the_owner_name_does_not_shadow_the_owner_fold() -> Result<(), String> {
    let test = "use ranges::*;\n\nmod rival {\n    pub fn sum_to(_n: u32) -> u32 { 6 }\n}\n\n#[test]\nfn pins() {\n    assert_eq!(sum_to(4), 10);\n}\n";
    let index = index_with_test(test)?;
    let owner = owner_from_index(&index)?;
    let fact = test_from_index(&index)?;
    let baseline = owner
        .body
        .as_str()
        .replace("    (0..=n).sum()", "    (0..n).sum()");
    assert!(matches!(
        owner_change_visibility(&owner, &baseline, &[&fact], false, Some(&index)),
        RangeChangeVisibility::ExactInputSeparates(_)
            | RangeChangeVisibility::InexactInputSeparates(_)
    ));
    Ok(())
}

#[test]
fn root_rival_import_after_the_first_test_shadows_the_owner_fold() -> Result<(), String> {
    let test = "use ranges::*;\n\n#[test]\nfn pins() {\n    assert_eq!(sum_to(3), 6);\n}\n\nuse ranges::rival::sum_to;\n";
    let index = index_with_test(test)?;
    let owner = owner_from_index(&index)?;
    let fact = test_from_index(&index)?;
    let baseline = owner
        .body
        .as_str()
        .replace("    (0..=n).sum()", "    (0..n).sum()");
    assert_eq!(
        owner_change_visibility(&owner, &baseline, &[&fact], false, Some(&index)),
        RangeChangeVisibility::NotEstablished
    );
    Ok(())
}

#[test]
fn root_rival_import_beyond_cfg_test_mod_shadows_the_owner_fold() -> Result<(), String> {
    let test = "use ranges::*;\nuse ranges::rival::sum_to;\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn pins() {\n        assert_eq!(sum_to(3), 6);\n    }\n}\n";
    let index = index_with_test(test)?;
    let owner = owner_from_index(&index)?;
    let fact = test_from_index(&index)?;
    let baseline = owner
        .body
        .as_str()
        .replace("    (0..=n).sum()", "    (0..n).sum()");
    assert_eq!(
        owner_change_visibility(&owner, &baseline, &[&fact], false, Some(&index)),
        RangeChangeVisibility::NotEstablished
    );
    Ok(())
}

#[test]
fn module_level_aliased_rival_import_shadows_the_owner_fold() -> Result<(), String> {
    let test = "use ranges::rival::sum_to as sum_to;\n\n#[test]\nfn pins() {\n    assert_eq!(sum_to(3), 6);\n}\n";
    let index = index_with_test(test)?;
    let owner = owner_from_index(&index)?;
    let fact = test_from_index(&index)?;
    let baseline = owner
        .body
        .as_str()
        .replace("    (0..=n).sum()", "    (0..n).sum()");
    assert_eq!(
        owner_change_visibility(&owner, &baseline, &[&fact], false, Some(&index)),
        RangeChangeVisibility::NotEstablished
    );
    Ok(())
}
