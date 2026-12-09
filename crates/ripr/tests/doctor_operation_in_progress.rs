//! `ripr doctor` names an interrupted rebase, merge, cherry-pick or revert
//! under the files and reftable ref backends (#18030). Each case stops a real
//! Git operation in a conflict and drives the real binary. Under reftable,
//! `CHERRY_PICK_HEAD` and `REVERT_HEAD` are refs rather than files, so a
//! file-existence probe alone stays silent there.
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn git_raw(root: &Path, args: &[&str]) -> Result<Output, String> {
    Command::new("git")
        .current_dir(root)
        .args(args)
        .env("GIT_EDITOR", "true")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .map_err(|error| format!("spawn git {args:?}: {error}"))
}

fn git_ok(root: &Path, args: &[&str]) -> Result<(), String> {
    let out = git_raw(root, args)?;
    out.status.success().then_some(()).ok_or_else(|| {
        format!(
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        )
    })
}

/// Whether the installed Git can create a reftable repository (>= 2.45). The
/// gate is explicit: an unsupported Git prints its reason, and on a hosted
/// Linux runner (whose Git is >= 2.45) or with `RIPR_REQUIRE_REFTABLE=1` it
/// fails instead of skipping, so the required lane cannot pass by skipping.
fn reftable_supported() -> Result<bool, String> {
    let probe = std::env::temp_dir().join(format!(
        "ripr-op-reftable-probe-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&probe).map_err(|error| error.to_string())?;
    let _guard = Scratch(probe.clone());
    if git_raw(&probe, &["init", "-q", "--ref-format=reftable"])?
        .status
        .success()
    {
        return Ok(true);
    }
    let version = git_raw(&probe, &["--version"])?;
    let version = String::from_utf8_lossy(&version.stdout);
    let hosted_linux = cfg!(target_os = "linux") && std::env::var_os("GITHUB_ACTIONS").is_some();
    if hosted_linux || std::env::var_os("RIPR_REQUIRE_REFTABLE").is_some() {
        return Err(format!(
            "reftable is required here (hosted Linux runner or RIPR_REQUIRE_REFTABLE) but `{}` cannot init --ref-format=reftable",
            version.trim()
        ));
    }
    eprintln!(
        "SKIPPED reftable operation tests: `{}` lacks reftable (needs Git >= 2.45)",
        version.trim()
    );
    Ok(false)
}

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

fn commit_file(root: &Path, text: &str, message: &str) -> Result<(), String> {
    std::fs::write(root.join("f.txt"), text).map_err(|error| error.to_string())?;
    git_ok(root, &["add", "f.txt"])?;
    git_ok(root, &["commit", "-q", "-m", message])
}

/// A repository where `side` and `main` rewrite the same line, so each
/// operation below stops on a conflict.
fn conflict_repo(label: &str, backend: &str) -> Result<Scratch, String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-op-{label}-{backend}-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let scratch = Scratch(root.clone());
    // `files` is the default; `--ref-format` only exists on Git >= 2.45.
    let mut init = vec!["init", "-q", "-b", "main"];
    if backend == "reftable" {
        init.push("--ref-format=reftable");
    }
    git_ok(&root, &init)?;
    git_ok(&root, &["config", "user.email", "ripr@example.invalid"])?;
    git_ok(&root, &["config", "user.name", "ripr tests"])?;
    git_ok(&root, &["config", "commit.gpgsign", "false"])?;
    commit_file(&root, "a\n", "base")?;
    git_ok(&root, &["checkout", "-q", "-b", "side"])?;
    commit_file(&root, "b\n", "side")?;
    git_ok(&root, &["checkout", "-q", "main"])?;
    commit_file(&root, "c\n", "main")?;
    Ok(scratch)
}

fn doctor_text(root: &Path) -> Result<String, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["doctor", "--root"])
        .arg(root)
        .output()
        .map_err(|error| format!("spawn ripr doctor: {error}"))?;
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn check_backend(backend: &str) -> Result<(), String> {
    for operation in ["rebase", "merge", "cherry-pick", "revert"] {
        let scratch = conflict_repo(operation, backend)?;
        let root = &scratch.0;
        if backend == "reftable" {
            let shown = git_raw(root, &["rev-parse", "--show-ref-format"])?.stdout;
            assert_eq!(String::from_utf8_lossy(&shown).trim(), "reftable");
        }
        let clean = doctor_text(root)?;
        assert!(
            !clean.contains(&format!("mid-{operation}")),
            "{operation}/{backend}: no operation yet: {clean}"
        );
        let stop = match operation {
            "merge" => git_raw(root, &["merge", "side"])?,
            "cherry-pick" => git_raw(root, &["cherry-pick", "side"])?,
            "revert" => git_raw(root, &["revert", "HEAD~1"])?,
            _ => {
                git_ok(root, &["checkout", "-q", "side"])?;
                git_raw(root, &["rebase", "main"])?
            }
        };
        assert!(
            !stop.status.success(),
            "{operation}/{backend}: fixture must stop on a conflict"
        );
        let text = doctor_text(root)?;
        for needle in [
            format!("mid-{operation}"),
            format!("git {operation} --continue"),
            format!("git {operation} --abort"),
        ] {
            assert!(
                text.contains(&needle),
                "{operation}/{backend}: doctor must say {needle:?}: {text}"
            );
        }
        git_ok(root, &[operation, "--abort"])?;
        let after = doctor_text(root)?;
        assert!(
            !after.contains(&format!("mid-{operation}")),
            "{operation}/{backend}: aborted: {after}"
        );
    }
    Ok(())
}

#[test]
fn doctor_names_each_interrupted_operation_under_the_files_backend() -> Result<(), String> {
    check_backend("files")
}

#[test]
fn doctor_names_each_interrupted_operation_under_the_reftable_backend() -> Result<(), String> {
    if !reftable_supported()? {
        return Ok(());
    }
    check_backend("reftable")
}
