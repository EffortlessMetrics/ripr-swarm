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
fn a_deleted_superproject_config_still_applies_to_committed_runs()
-> Result<(), Box<dyn std::error::Error>> {
    use crate::analysis::committed_source::{probe, with_overlay};
    use crate::testing::fixture_git::{FIXTURE_GIT_DEADLINE, fixture_git_ok};

    let parent = tempfile::tempdir()?;
    let root = parent.path().join("app");
    std::fs::create_dir(&root)?;
    let commit = [
        "-c",
        "user.name=Fixture",
        "-c",
        "user.email=fixture@example.invalid",
        "commit",
        "-qm",
        "fixture",
    ];
    fixture_git_ok(parent.path(), &["init", "-q"])?;
    fixture_git_ok(&root, &["init", "-q"])?;
    std::fs::write(root.join("package.json"), "{}")?;
    fixture_git_ok(&root, &["add", "package.json"])?;
    fixture_git_ok(&root, &commit)?;
    // Adding the nested repository records a gitlink to the child's HEAD.
    let config = parent.path().join("vitest.config.ts");
    std::fs::write(
        &config,
        "export default {test: {setupFiles: ['./setup.ts']}};",
    )?;
    fixture_git_ok(parent.path(), &["add", "app", "vitest.config.ts"])?;
    fixture_git_ok(parent.path(), &commit)?;
    std::fs::remove_file(config)?;

    let check = || plain_package(&root, Path::new("src/m.ts"), Path::new("test/m.test.ts"));
    assert_eq!(check(), Some(()));
    let overlay = probe(&root, Some(FIXTURE_GIT_DEADLINE))?
        .ok_or("the deleted superproject config must invalidate the committed view")?;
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
