#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::test_grip_evidence"))]
use super::*;
use crate::analysis::facts::build_index;
use crate::analysis::test_grip_evidence::tests::claim_index_fixture_root;
use std::fs;

#[test]
fn module_extraction_visibility_requires_ordinary_module_placement() -> Result<(), String> {
    for (declaration, owner_attribute, expected) in [
        ("mod child;", "", true),
        ("#[path = \"child.rs\"] mod child;", "", false),
        ("#[rewrite] mod child;", "", false),
        ("mod child;", "#[rewrite]\n", false),
        ("#![rewrite]\nmod child;", "", false),
    ] {
        let root = claim_index_fixture_root(4680)?;
        fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"private-placement-fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )
        .map_err(|error| error.to_string())?;
        fs::write(
            root.join("src/lib.rs"),
            format!("{declaration}\n#[cfg(test)] mod tests {{\n#[test]\nfn exact_value() {{ assert_eq!(super::child::compute(), 9); }}\n}}\n"),
        )
        .map_err(|error| error.to_string())?;
        fs::write(
            root.join("src/child.rs"),
            format!("{owner_attribute}fn compute() -> i32 {{ 9 }}\n"),
        )
        .map_err(|error| error.to_string())?;
        let index = build_index(
            &root,
            &[PathBuf::from("src/lib.rs"), PathBuf::from("src/child.rs")],
        )?;
        assert_eq!(index.tests().len(), 1);
        let owner = index
            .functions()
            .iter()
            .find(|function| function.id.0 == "src/child.rs::compute")
            .ok_or("indexed owner")?;
        let context = CompactGripContext::new(&index);
        // This checks the new negative authority itself. Refusing a
        // placement claim does not assert that the call is accessible or
        // endorse the pre-existing relation fallback in unknown contexts.
        assert_eq!(
            PrivateVisibilityMemo::default().proven_inaccessible(
                &context,
                owner,
                &index.tests()[0],
            ),
            expected,
            "{declaration} / {owner_attribute}"
        );
    }
    Ok(())
}
