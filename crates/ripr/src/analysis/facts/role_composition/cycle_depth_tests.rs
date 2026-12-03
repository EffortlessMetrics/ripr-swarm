use super::*;

fn temp_dir(name: &str) -> Result<PathBuf, String> {
    let root = std::env::temp_dir().join(format!(
        "role-cycle-{name}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default()
    ));
    std::fs::create_dir_all(root.join("src"))
        .map_err(|error| format!("create {}: {error}", root.display()))?;
    Ok(root)
}

// XnBs (review): the cycle guard at resolve() must stay exercised —
// mutual #[path] declarations keep Production roles and name the cycle
// reason on the provenance chain.
#[test]
fn mutual_module_path_cycle_fails_closed_with_cycle_reason() -> Result<(), String> {
    let root = temp_dir("role-cycle-mutual")?;
    std::fs::write(
        root.join("src/a.rs"),
        "#[path = \"b.rs\"]\nmod b;\n\npub fn a_helper() -> i32 { 1 }\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("src/b.rs"),
        "#[path = \"a.rs\"]\nmod a;\n\npub fn b_helper() -> i32 { 2 }\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(root.join("src/lib.rs"), "#[path = \"a.rs\"]\nmod a;\n")
        .map_err(|error| error.to_string())?;

    let index = crate::analysis::facts::build_index(
        &root,
        &[
            PathBuf::from("src/a.rs"),
            PathBuf::from("src/b.rs"),
            PathBuf::from("src/lib.rs"),
        ],
    )
    .map_err(|error| error.to_string())?;

    // The mutual pair resolves as ambiguous parents (both declarations
    // reach both files) — fail-closed before any recursion.
    for (file, helper) in [("src/a.rs", "a_helper"), ("src/b.rs", "b_helper")] {
        let facts = index
            .files()
            .get(Path::new(file))
            .ok_or_else(|| format!("expected {file} in the index"))?;
        for function in &facts.functions {
            if function.name == helper {
                assert_eq!(
                    function.source_role,
                    FunctionSourceRole::Production,
                    "mutual cycle must keep {helper} production"
                );
            }
        }
        let provenance = &index.files().at(Path::new(file)).data().role_provenance;
        assert_eq!(
            provenance.earliest_unresolved_reason.as_deref(),
            Some(REASON_MODULE_AMBIGUOUS_PARENT),
            "{file} must name the ambiguity reason"
        );
    }
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn self_referential_module_path_names_the_cycle_reason() -> Result<(), String> {
    let root = temp_dir("role-cycle-self")?;
    std::fs::write(
        root.join("src/lib.rs"),
        "#[path = \"lib.rs\"]
mod self_cycle;

pub fn helper() -> i32 { 1 }
",
    )
    .map_err(|error| error.to_string())?;

    let index = crate::analysis::facts::build_index(&root, &[PathBuf::from("src/lib.rs")])
        .map_err(|error| error.to_string())?;

    let provenance = &index
        .files()
        .at(Path::new("src/lib.rs"))
        .data()
        .role_provenance;
    assert_eq!(
        provenance.earliest_unresolved_reason.as_deref(),
        Some(REASON_MODULE_CYCLE_OR_DEPTH_LIMIT),
        "a self-referential module path must name the cycle reason"
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}
