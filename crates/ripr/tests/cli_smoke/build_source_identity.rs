//! Exercise the actual provenance producer with only the linked contract dirty.

use super::{git_stdout, run_command, run_command_with_env, run_git};
use std::fs;
use std::path::Path;

#[test]
fn contract_edit_invalidates_the_build_identity() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    let facade = root.join("crates/ripr");
    let contract = root.join("crates/ripr-contract");
    for dir in [&facade, &contract] {
        fs::create_dir_all(dir.join("src"))?;
        fs::write(dir.join("Cargo.toml"), "")?;
    }
    fs::create_dir(facade.join("vendor"))?;
    fs::write(facade.join("build.rs"), "")?;
    fs::write(root.join("Cargo.lock"), "")?;
    let input = contract.join("src/lib.rs");
    let original = "pub const VALUE: u8 = 1;";
    fs::write(&input, original)?;
    run_git(root, &["init"])?;
    // The producer runs from the facade. A user's display preference must
    // not hide changes in the sibling contract from its identity check.
    run_git(root, &["config", "diff.relative", "true"])?;
    run_git(root, &["add", "."])?;
    run_git(
        root,
        &[
            "-c",
            "user.name=RIPR test",
            "-c",
            "user.email=ripr@example.invalid",
            "commit",
            "-m",
            "fixture",
        ],
    )?;

    let binary = root.join(format!("build-script{}", std::env::consts::EXE_SUFFIX));
    let producer = Path::new(env!("CARGO_MANIFEST_DIR")).join("build.rs");
    let compiler = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into());
    let compiled = run_command(
        &compiler,
        Some(root),
        &[
            "--edition=2024",
            producer.to_str().ok_or("producer path")?,
            "-o",
            binary.to_str().ok_or("binary path")?,
        ],
    )?;
    assert!(compiled.status.success(), "{compiled:?}");
    let run = |profile| -> Result<String, Box<dyn std::error::Error>> {
        let output = run_command_with_env(
            binary.to_str().ok_or("binary path")?,
            &facade,
            &[],
            &[
                ("PROFILE", profile),
                ("CARGO_MANIFEST_DIR", facade.to_str().ok_or("fixture path")?),
            ],
        )?;
        assert!(output.status.success(), "{output:?}");
        Ok(String::from_utf8(output.stdout)?)
    };
    let head = git_stdout(root, &["rev-parse", "HEAD"])?;
    let commit = format!("cargo:rustc-env=RIPR_BUILD_COMMIT={head}");
    let assert_identity = |build: &str, dirty: bool| {
        let flag = format!("cargo:rustc-env=RIPR_BUILD_COMMIT_DIRTY={dirty}");
        assert!(build.lines().any(|line| line == commit), "{build}");
        assert!(build.lines().any(|line| line == flag), "{build}");
    };
    let clean = run("debug")?;
    let release = run("release")?;
    assert_identity(&clean, false);
    assert_identity(&release, false);
    fs::write(&input, "pub const VALUE: u8 = 2;")?;
    let dev = run("debug")?;
    assert_identity(&dev, true);
    assert!(
        dev.lines()
            .any(|line| line == "cargo:rustc-env=RIPR_BUILD_SOURCE_DIGEST=")
    );
    let contract_src = fs::canonicalize(contract.join("src"))?;
    let watches_contract = dev
        .lines()
        .filter_map(|line| line.strip_prefix("cargo:rerun-if-changed="))
        .filter_map(|path| fs::canonicalize(facade.join(path)).ok())
        .any(|path| path == contract_src);
    assert!(watches_contract, "{dev}");
    let digest = |output: String| -> Result<String, Box<dyn std::error::Error>> {
        Ok(output
            .lines()
            .find_map(|line| line.strip_prefix("cargo:rustc-env=RIPR_BUILD_SOURCE_DIGEST="))
            .filter(|value| !value.is_empty())
            .ok_or("missing release source digest")?
            .to_owned())
    };
    let first = digest(run("release")?)?;
    assert_eq!(first, digest(run("release")?)?);
    fs::write(&input, "pub const VALUE: u8 = 3;")?;
    assert_ne!(first, digest(run("release")?)?);

    // #19433: with 3 staged, both 3 and 4 on disk are dirty. Restoring
    // 1 leaves Cargo compiling the original input even before unstage.
    let path = "crates/ripr-contract/src/lib.rs";
    run_git(root, &["add", path])?;
    assert_identity(&run("debug")?, true);
    fs::write(&input, "pub const VALUE: u8 = 4;")?;
    assert_identity(&run("debug")?, true);
    fs::write(&input, original)?;
    assert_eq!(
        git_stdout(root, &["diff", "--cached", "--name-only"])?,
        path
    );
    run_git(root, &["diff", "--quiet", "HEAD", "--", path])?;
    let restored = run("debug")?;
    assert_eq!(restored, clean);
    assert_eq!(run("release")?, release);
    let git_dir = fs::canonicalize(root.join(".git"))?;
    assert!(watched_git_state(&restored, &facade, &git_dir).is_empty());
    run_git(root, &["restore", "--staged", path])?;
    assert_eq!(run("debug")?, restored);

    // A tracked diff alone would miss this new source.
    fs::write(contract.join("src/new.rs"), "pub const EXTRA: u8 = 4;")?;
    assert_identity(&run("debug")?, true);
    Ok(())
}

/// The bytes of every watched path under `git_dir`, files and directory
/// listings alike. Cargo re-runs the build script when one of them changes.
fn watched_git_state(output: &str, facade: &Path, git_dir: &Path) -> Vec<(String, Vec<u8>)> {
    fn read(path: &Path, state: &mut Vec<(String, Vec<u8>)>) {
        if let Ok(entries) = fs::read_dir(path) {
            state.push((path.display().to_string(), Vec::new()));
            let mut children: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
            children.sort();
            for child in children {
                read(&child, state);
            }
        } else if let Ok(bytes) = fs::read(path) {
            state.push((path.display().to_string(), bytes));
        }
    }
    let mut state = Vec::new();
    let mut paths: Vec<_> = output
        .lines()
        .filter_map(|line| line.strip_prefix("cargo:rerun-if-changed="))
        .filter_map(|path| fs::canonicalize(facade.join(path)).ok())
        .filter(|path| path.starts_with(git_dir))
        .collect();
    paths.sort();
    for path in paths {
        read(&path, &mut state);
    }
    state
}

/// #19433: a clean dev build does not follow `HEAD`; a release build and a
/// build with edited inputs do, on a loose branch and on a packed branch
/// whose name has a directory part, where the commit rewrites neither `HEAD`
/// nor `packed-refs` and the branch's loose directory does not exist yet.
#[test]
fn only_release_and_dirty_builds_watch_head() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    let facade = root.join("crates/ripr");
    fs::create_dir_all(facade.join("src"))?;
    fs::write(facade.join("Cargo.toml"), "")?;
    fs::write(facade.join("build.rs"), "")?;
    fs::write(root.join("Cargo.lock"), "")?;
    let input = facade.join("src/lib.rs");
    fs::write(&input, "pub const VALUE: u8 = 1;")?;
    fs::write(root.join("NOTES.md"), "one")?;
    run_git(root, &["init"])?;
    let commit = |message: &str| -> Result<(), Box<dyn std::error::Error>> {
        run_git(root, &["add", "."])?;
        run_git(
            root,
            &[
                "-c",
                "user.name=RIPR test",
                "-c",
                "user.email=ripr@example.invalid",
                "commit",
                "-m",
                message,
            ],
        )?;
        Ok(())
    };
    commit("fixture")?;
    let git_dir = fs::canonicalize(root.join(".git"))?;

    let binary = root.join(format!("build-script{}", std::env::consts::EXE_SUFFIX));
    let producer = Path::new(env!("CARGO_MANIFEST_DIR")).join("build.rs");
    let compiler = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into());
    let compiled = run_command(
        &compiler,
        Some(&std::env::temp_dir()),
        &[
            "--edition=2024",
            producer.to_str().ok_or("producer path")?,
            "-o",
            binary.to_str().ok_or("binary path")?,
        ],
    )?;
    assert!(compiled.status.success(), "{compiled:?}");
    fs::write(root.join(".git/info/exclude"), "/build-script*\n")?;
    let run = |profile| -> Result<String, Box<dyn std::error::Error>> {
        let output = run_command_with_env(
            binary.to_str().ok_or("binary path")?,
            &facade,
            &[],
            &[
                ("PROFILE", profile),
                ("CARGO_MANIFEST_DIR", facade.to_str().ok_or("fixture path")?),
            ],
        )?;
        assert!(output.status.success(), "{output:?}");
        Ok(String::from_utf8(output.stdout)?)
    };
    let state = |output: &str| watched_git_state(output, &facade, &git_dir);
    let commit_of = |output: &str| {
        output
            .lines()
            .find_map(|line| line.strip_prefix("cargo:rustc-env=RIPR_BUILD_COMMIT="))
            .map(str::to_owned)
    };
    let edits = std::cell::Cell::new(1_u8);
    let next_edit = || {
        edits.set(edits.get() + 1);
        edits.get()
    };
    let docs_only_commit = || -> Result<(), Box<dyn std::error::Error>> {
        fs::write(root.join("NOTES.md"), next_edit().to_string())?;
        commit("notes")
    };

    // Third round: the same packed branch with reflogs off, where only the
    // nearest existing directory above the branch's loose ref changes.
    for (packed_branch, reflog) in [
        (None, true),
        (Some("topic/deep/x"), true),
        (Some("other/deep/y"), false),
    ] {
        if !reflog {
            run_git(root, &["config", "core.logAllRefUpdates", "false"])?;
            fs::remove_dir_all(git_dir.join("logs"))?;
        }
        if let Some(branch) = packed_branch {
            run_git(root, &["checkout", "-b", branch])?;
            run_git(root, &["pack-refs", "--all"])?;
            let prefix = branch.split('/').next().ok_or("branch prefix")?;
            assert!(!git_dir.join("refs/heads").join(prefix).exists());
        }
        // Clean dev build: nothing inside the Git directory is watched.
        let dev = run("debug")?;
        assert!(dev.contains("RIPR_BUILD_COMMIT_DIRTY=false"), "{dev}");
        assert_eq!(state(&dev), Vec::new(), "{dev}");

        // Release build: a commit that changes no input changes a watched path.
        let release = run("release")?;
        let before = state(&release);
        assert!(!before.is_empty(), "{release}");
        docs_only_commit()?;
        assert_ne!(before, state(&release), "{release}");
        assert_ne!(commit_of(&release), commit_of(&run("release")?));

        // A dev build with an edited input follows HEAD too, so committing
        // the edit re-stamps it clean.
        if packed_branch.is_some() {
            run_git(root, &["pack-refs", "--all"])?;
        }
        fs::write(&input, format!("pub const VALUE: u8 = {};", next_edit()))?;
        let dirty = run("debug")?;
        assert!(dirty.contains("RIPR_BUILD_COMMIT_DIRTY=true"), "{dirty}");
        let before = state(&dirty);
        commit("input")?;
        assert_ne!(before, state(&dirty), "{dirty}");
        assert_eq!(reflog, git_dir.join("logs/HEAD").exists());
        assert!(run("debug")?.contains("RIPR_BUILD_COMMIT_DIRTY=false"));
    }
    Ok(())
}
