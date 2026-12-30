#![cfg(not(ripr_lib_test_skip = "analysis::workspace"))]
use super::{discover_rust_files, discover_rust_files_tolerating_unreadable};
use crate::testing::fixture_git::fixture_git_ok;
use std::fs;
use std::path::{Path, PathBuf};

fn temp_root(label: &str) -> PathBuf {
    std::env::temp_dir().join(format!("ripr-walk-prune-{label}-{}", std::process::id()))
}

fn write(path: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    fs::write(path, content).map_err(|error| error.to_string())
}

fn seed_package(root: &Path) -> Result<(), String> {
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"p\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    write(&root.join("src/lib.rs"), "pub fn f() -> i32 { 1 }\n")?;
    write(
        &root.join("tests/a.rs"),
        "#[test]\nfn t() { assert_eq!(p::f(), 1); }\n",
    )?;
    Ok(())
}

/// #20757: gitignored nested repositories must not inflate workspace discovery.
#[test]
fn gitignored_nested_worktree_does_not_inflate_discover_count() -> Result<(), String> {
    let root = temp_root("nested-worktree");
    let _ = fs::remove_dir_all(&root);
    seed_package(&root)?;
    write(&root.join(".gitignore"), ".claude/\n")?;
    fixture_git_ok(&root, &["init", "-q", "-b", "main"])?;
    fixture_git_ok(&root, &["add", "-A"])?;
    fixture_git_ok(
        &root,
        &[
            "-c",
            "user.name=a",
            "-c",
            "user.email=a@b",
            "commit",
            "-qm",
            "base",
        ],
    )?;

    const N: usize = 200;
    for index in 0..N {
        let path = root.join(format!(".claude/worktrees/a/{index}/f{index}.rs"));
        let source = format!("pub fn g{index}() {{}}\n");
        write(&path, &source)?;
    }
    fixture_git_ok(
        &root.join(".claude/worktrees/a"),
        &["init", "-q", "-b", "main"],
    )?;

    let (files, _) = discover_rust_files_tolerating_unreadable(&root)?;
    let _ = fs::remove_dir_all(&root);
    assert_eq!(
        files,
        vec![PathBuf::from("src/lib.rs"), PathBuf::from("tests/a.rs"),],
        "nested gitignored worktrees must not be indexed"
    );
    Ok(())
}

#[test]
fn nested_git_worktree_file_inside_ignored_directory_is_skipped() -> Result<(), String> {
    let root = temp_root("nested-gitfile");
    let _ = fs::remove_dir_all(&root);
    seed_package(&root)?;
    write(&root.join(".gitignore"), "scratch/\n")?;
    fixture_git_ok(&root, &["init", "-q", "-b", "main"])?;
    let nested = root.join("scratch/wt");
    write(&nested.join("src/extra.rs"), "pub fn x() {}\n")?;
    write(
        &nested.join(".git"),
        "gitdir: /nonexistent/.git/worktrees/wt\n",
    )?;
    let (files, _) = discover_rust_files_tolerating_unreadable(&root)?;
    let _ = fs::remove_dir_all(&root);
    assert!(
        !files.iter().any(|path| path.starts_with("scratch/")),
        "nested checkout markers inside gitignored trees must not be walked: {files:?}"
    );
    Ok(())
}

#[test]
fn gitignore_change_between_run_scopes_updates_prune_rules() -> Result<(), String> {
    let root = temp_root("gitignore-scope-refresh");
    let _ = fs::remove_dir_all(&root);
    seed_package(&root)?;
    write(&root.join("vendor-cache/stray.rs"), "pub fn stray() {}\n")?;
    fixture_git_ok(&root, &["init", "-q", "-b", "main"])?;
    let files_without_ignore = {
        let _scope = crate::analysis::syntax::run_memo::enter();
        discover_rust_files(&root)?
    };
    write(&root.join(".gitignore"), "vendor-cache/\n")?;
    let files_with_ignore = {
        let _scope = crate::analysis::syntax::run_memo::enter();
        discover_rust_files(&root)?
    };
    let _ = fs::remove_dir_all(&root);
    assert!(
        files_without_ignore
            .iter()
            .any(|path| path == "vendor-cache/stray.rs"),
        "pre-ignore discovery must index the vendor tree: {files_without_ignore:?}"
    );
    assert!(
        !files_with_ignore
            .iter()
            .any(|path| path.starts_with("vendor-cache/")),
        "a new run scope must observe the updated gitignore: {files_with_ignore:?}"
    );
    Ok(())
}

#[test]
fn gitignored_unreferenced_rust_files_are_skipped() -> Result<(), String> {
    let root = temp_root("ignored-unreferenced");
    let _ = fs::remove_dir_all(&root);
    seed_package(&root)?;
    write(&root.join(".gitignore"), "vendor-cache/\n")?;
    fixture_git_ok(&root, &["init", "-q", "-b", "main"])?;
    write(&root.join("vendor-cache/stray.rs"), "pub fn stray() {}\n")?;
    let files = discover_rust_files(&root)?;
    let _ = fs::remove_dir_all(&root);
    assert_eq!(
        files,
        vec![PathBuf::from("src/lib.rs"), PathBuf::from("tests/a.rs"),]
    );
    Ok(())
}

/// #20226 control: manifest-declared target paths inside gitignored directories
/// stay reachable.
#[test]
fn declared_test_target_in_gitignored_directory_still_discovered() -> Result<(), String> {
    let root = temp_root("ignored-declared-target");
    let _ = fs::remove_dir_all(&root);
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"p\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n\
         [[test]]\nname = \"secret\"\npath = \"ignored/harness.rs\"\nharness = false\n",
    )?;
    write(&root.join("src/lib.rs"), "pub fn f() -> i32 { 1 }\n")?;
    write(
        &root.join("ignored/harness.rs"),
        "#[test]\nfn secret() { assert_eq!(p::f(), 1); }\n",
    )?;
    write(&root.join(".gitignore"), "ignored/\n")?;
    fixture_git_ok(&root, &["init", "-q", "-b", "main"])?;
    let files = discover_rust_files(&root)?;
    let _ = fs::remove_dir_all(&root);
    assert!(
        files.iter().any(|path| path == "ignored/harness.rs"),
        "declared test targets in gitignored directories must be discovered: {files:?}"
    );
    Ok(())
}

#[test]
fn declared_target_with_parent_segments_in_gitignored_directory_still_discovered()
-> Result<(), String> {
    let root = temp_root("ignored-parent-target");
    let _ = fs::remove_dir_all(&root);
    write(
        &root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/p\"]\nresolver = \"2\"\n",
    )?;
    write(
        &root.join("crates/p/Cargo.toml"),
        "[package]\nname = \"p\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n\
         [[test]]\nname = \"secret\"\npath = \"../../ignored/harness.rs\"\nharness = false\n",
    )?;
    write(
        &root.join("crates/p/src/lib.rs"),
        "pub fn f() -> i32 { 1 }\n",
    )?;
    write(
        &root.join("ignored/harness.rs"),
        "#[test]\nfn secret() { assert_eq!(p::f(), 1); }\n",
    )?;
    write(&root.join(".gitignore"), "ignored/\n")?;
    fixture_git_ok(&root, &["init", "-q", "-b", "main"])?;
    let files = discover_rust_files(&root)?;
    let _ = fs::remove_dir_all(&root);
    assert!(
        files.iter().any(|path| path == "ignored/harness.rs"),
        "lexically resolved declare targets must admit gitignored trees: {files:?}"
    );
    Ok(())
}

#[test]
fn workspace_member_with_nested_git_directory_is_still_discovered() -> Result<(), String> {
    let root = temp_root("member-nested-git");
    let _ = fs::remove_dir_all(&root);
    write(
        &root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"inner\"]\nresolver = \"2\"\n",
    )?;
    write(
        &root.join("inner/Cargo.toml"),
        "[package]\nname = \"inner\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    write(&root.join("inner/src/lib.rs"), "pub fn f() -> i32 { 1 }\n")?;
    write(
        &root.join("inner/tests/a.rs"),
        "#[test]\nfn t() { assert_eq!(inner::f(), 1); }\n",
    )?;
    fixture_git_ok(&root.join("inner"), &["init", "-q", "-b", "main"])?;
    fixture_git_ok(&root, &["init", "-q", "-b", "main"])?;
    let files = discover_rust_files(&root)?;
    let _ = fs::remove_dir_all(&root);
    assert!(
        files.iter().any(|path| path == "inner/tests/a.rs"),
        "nested-git workspace members must stay indexed: {files:?}"
    );
    Ok(())
}

#[test]
fn glob_workspace_member_with_nested_git_directory_is_still_discovered() -> Result<(), String> {
    let root = temp_root("glob-member-nested-git");
    let _ = fs::remove_dir_all(&root);
    write(
        &root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/*\"]\nresolver = \"2\"\n",
    )?;
    write(
        &root.join("crates/inner/Cargo.toml"),
        "[package]\nname = \"inner\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    write(
        &root.join("crates/inner/src/lib.rs"),
        "pub fn f() -> i32 { 1 }\n",
    )?;
    write(
        &root.join("crates/inner/tests/a.rs"),
        "#[test]\nfn t() { assert_eq!(inner::f(), 1); }\n",
    )?;
    fixture_git_ok(&root.join("crates/inner"), &["init", "-q", "-b", "main"])?;
    fixture_git_ok(&root, &["init", "-q", "-b", "main"])?;
    let files = discover_rust_files(&root)?;
    let _ = fs::remove_dir_all(&root);
    assert!(
        files.iter().any(|path| path == "crates/inner/tests/a.rs"),
        "glob workspace members with nested git must stay indexed: {files:?}"
    );
    Ok(())
}

#[test]
fn glob_workspace_member_in_gitignore_is_still_discovered() -> Result<(), String> {
    let root = temp_root("glob-member-gitignore");
    let _ = fs::remove_dir_all(&root);
    write(
        &root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/*\"]\nresolver = \"2\"\n",
    )?;
    write(
        &root.join("crates/inner/Cargo.toml"),
        "[package]\nname = \"inner\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    write(
        &root.join("crates/inner/src/lib.rs"),
        "pub fn f() -> i32 { 1 }\n",
    )?;
    write(
        &root.join("crates/inner/tests/a.rs"),
        "#[test]\nfn t() { assert_eq!(inner::f(), 1); }\n",
    )?;
    write(&root.join(".gitignore"), "crates/inner/\n")?;
    fixture_git_ok(&root, &["init", "-q", "-b", "main"])?;
    let files = discover_rust_files(&root)?;
    let _ = fs::remove_dir_all(&root);
    assert!(
        files.iter().any(|path| path == "crates/inner/tests/a.rs"),
        "glob workspace members inside gitignore must stay indexed: {files:?}"
    );
    Ok(())
}

#[test]
fn tracked_workspace_member_rust_files_still_discovered() -> Result<(), String> {
    let root = temp_root("workspace-member");
    let _ = fs::remove_dir_all(&root);
    write(
        &root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/a\"]\nresolver = \"2\"\n",
    )?;
    write(
        &root.join("crates/a/Cargo.toml"),
        "[package]\nname = \"a\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    write(
        &root.join("crates/a/src/lib.rs"),
        "pub fn a() -> i32 { 1 }\n",
    )?;
    let files = discover_rust_files(&root)?;
    let _ = fs::remove_dir_all(&root);
    assert!(
        files.iter().any(|path| path == "crates/a/src/lib.rs"),
        "workspace members must stay in the discovery set: {files:?}"
    );
    Ok(())
}

/// A flat module that declares a test module of the same name as its sibling
/// (`mod tests;` in `price.rs` beside `tests.rs`) is read once, below its own
/// folder, and a declared module in an ignored directory stays read.
#[test]
fn a_declared_module_in_an_ignored_directory_is_read_once() -> Result<(), String> {
    let root = temp_root("declared-module");
    let _ = fs::remove_dir_all(&root);
    seed_package(&root)?;
    write(
        &root.join(".gitignore"),
        "/target/\n/src/generated/\n/scratch/\n",
    )?;
    write(
        &root.join("src/lib.rs"),
        "mod price;\nmod tests;\nmod generated;\n",
    )?;
    write(&root.join("src/price.rs"), "mod tests;\nmod price;\n")?;
    write(&root.join("src/price/tests.rs"), "mod tests;\n")?;
    write(&root.join("src/tests.rs"), "mod tests;\n")?;
    write(&root.join("src/generated/mod.rs"), "mod table;\n")?;
    write(&root.join("src/generated/table.rs"), "pub fn t() {}\n")?;
    write(&root.join("scratch/loose.rs"), "pub fn l() {}\n")?;
    fixture_git_ok(&root, &["init", "-q", "-b", "main"])?;
    let found = discover_rust_files(&root)?;
    let _ = fs::remove_dir_all(&root);
    for wanted in [
        "src/generated/mod.rs",
        "src/generated/table.rs",
        "src/price/tests.rs",
    ] {
        assert!(
            found.contains(&PathBuf::from(wanted)),
            "{wanted}: {found:?}"
        );
    }
    assert!(
        !found.contains(&PathBuf::from("scratch/loose.rs")),
        "{found:?}"
    );
    Ok(())
}

/// A `mod` line of a test target, or one some build leaves out, admits an
/// ignored folder like any other: `cargo test` runs the test in it.
#[test]
fn a_module_of_a_test_target_in_an_ignored_directory_is_read() -> Result<(), String> {
    let root = temp_root("test-target-module");
    let _ = fs::remove_dir_all(&root);
    seed_package(&root)?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"p\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[[test]]\nname = \"declared\"\npath = \"checks/declared.rs\"\n",
    )?;
    write(
        &root.join(".gitignore"),
        "/src/made/\n/more/\n/tests/gen/\n/tests/suite/\n/tests/loose/\n/checks/gen/\n/benches/gen/\n",
    )?;
    write(
        &root.join("src/lib.rs"),
        "pub fn f() -> i32 { 1 }\n#[cfg(test)]\nmod made;\n#[cfg(feature = \"x\")]\n#[path = \"../more/extra.rs\"]\nmod extra;\n",
    )?;
    write(&root.join("tests/a.rs"), "mod gen;\n")?;
    write(&root.join("checks/declared.rs"), "mod gen;\n")?;
    write(&root.join("benches/speed.rs"), "mod gen;\nfn main() {}\n")?;
    let test = "#[test]\nfn t() { assert_eq!(p::f(), 1); }\n";
    for file in [
        "src/made/mod.rs",
        "more/extra.rs",
        "tests/gen/mod.rs",
        "tests/suite/main.rs",
        "tests/loose/helper.rs",
        "checks/gen/mod.rs",
        "benches/gen/mod.rs",
    ] {
        write(&root.join(file), test)?;
    }
    fixture_git_ok(&root, &["init", "-q", "-b", "main"])?;
    let found = discover_rust_files(&root)?;
    let _ = fs::remove_dir_all(&root);
    for wanted in [
        "src/made/mod.rs",
        "more/extra.rs",
        "tests/gen/mod.rs",
        "tests/suite/main.rs",
        "checks/gen/mod.rs",
        "benches/gen/mod.rs",
    ] {
        assert!(
            found.contains(&PathBuf::from(wanted)),
            "{wanted}: {found:?}"
        );
    }
    assert!(
        !found.contains(&PathBuf::from("tests/loose/helper.rs")),
        "{found:?}"
    );
    Ok(())
}
