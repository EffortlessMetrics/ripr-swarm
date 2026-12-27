#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]

use super::*;

#[test]
fn a_locally_deleted_runner_config_can_still_override_the_method() -> std::io::Result<()> {
    use crate::analysis::committed_source::{CommittedSourceOverlay, with_overlay};
    let dir = tempfile::tempdir()?;
    std::fs::create_dir(dir.path().join(".git"))?;
    let root = dir.path();
    std::fs::write(root.join("package.json"), "{}")?;
    let check = || plain_package(root, Path::new("src/m.ts"), Path::new("test/m.test.ts"));
    assert_eq!(check(), Some(()));
    let overlay =
        CommittedSourceOverlay::from_entries(root, []).with_snapshot_inputs(&["vitest.config.ts"]);
    assert_eq!(
        with_overlay(Some(std::sync::Arc::new(overlay)), check),
        None
    );
    Ok(())
}

#[test]
fn a_parent_vitest_config_can_override_a_plain_package() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    std::fs::create_dir(dir.path().join(".git"))?;
    let root = dir.path().join("package");
    std::fs::create_dir(&root)?;
    std::fs::write(
        root.join("package.json"),
        r#"{"scripts":{"test":"vitest run"}}"#,
    )?;
    let check = || plain_package(&root, Path::new("src/m.ts"), Path::new("test/m.test.ts"));
    assert_eq!(check(), Some(()));
    std::fs::write(
        dir.path().join("vite.config.ts"),
        "export default {test: {setupFiles: ['./setup.ts']}};",
    )?;
    assert_eq!(check(), None);
    Ok(())
}
