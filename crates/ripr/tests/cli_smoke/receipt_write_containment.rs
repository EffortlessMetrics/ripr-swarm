use super::{
    assert_success, ignore_remove_dir_all, init_git_fixture_repo, spawn_command,
    unique_temp_workspace,
};
use std::path::{Path, PathBuf};
use std::process::Output;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

struct Cleanup(PathBuf);
impl Drop for Cleanup {
    fn drop(&mut self) {
        ignore_remove_dir_all(&self.0);
    }
}

fn receipt(cwd: &Path, root: &Path, cache: &str, out: Option<&Path>) -> TestResult<Output> {
    let root = root.to_str().ok_or("fixture root is not UTF-8")?;
    let mut args = vec![
        "receipt",
        "write",
        "--gap",
        "g",
        "--verify-command",
        "true",
        "--status",
        "passed",
        "--root",
        root,
    ];
    if let Some(out) = out {
        args.extend(["--out", out.to_str().ok_or("fixture output is not UTF-8")?]);
    }
    Ok(spawn_command(
        env!("CARGO_BIN_EXE_ripr"),
        Some(cwd),
        &args,
        &[("RIPR_CACHE_DIR", cache)],
        None,
        Some(b""),
    )?)
}

#[test]
fn default_receipt_checks_the_selected_root_not_cwd() -> TestResult {
    let base = unique_temp_workspace("receipt-default-root-containment");
    std::fs::create_dir_all(&base)?;
    let _cleanup = Cleanup(base.clone());
    for (index, link) in ["target", "target/ripr/receipts"].iter().enumerate() {
        for cache_set in [false, true] {
            let slot = base.join(format!("{index}-{cache_set}"));
            let cwd = slot.join("cwd");
            let outside = slot.join("outside");
            let selected = slot.join("selected");
            for dir in [&cwd, &outside, &selected] {
                std::fs::create_dir_all(dir)?;
            }
            init_git_fixture_repo(&selected)?;
            let sentinel = b"owned outside bytes must not change\n";
            std::fs::write(outside.join("g.json"), sentinel)?;
            // #17768: the default receipt tree is the selected root's, so a
            // link there is the one that must be refused.
            let target = selected.join(link);
            std::fs::create_dir_all(target.parent().ok_or("link has no parent")?)?;
            std::os::unix::fs::symlink(&outside, &target)?;
            let cache = slot.join("cache");
            let cache = if cache_set {
                cache.to_str().ok_or("cache is not UTF-8")?
            } else {
                ""
            };
            // A missing root is refused earlier by the shared root refusal
            // (#15249). Both write nothing.
            for (root, refusal) in [
                (&selected, "resolves outside the workspace"),
                (&slot.join("missing"), "is not a directory"),
            ] {
                let output = receipt(&cwd, root, cache, None)?;
                assert!(
                    !output.status.success(),
                    "escaping default write succeeded: {output:?}"
                );
                assert!(
                    String::from_utf8_lossy(&output.stderr).contains(refusal),
                    "wrong refusal: {output:?}"
                );
                assert_eq!(std::fs::read(outside.join("g.json"))?, sentinel);
                assert_eq!(std::fs::read_dir(&outside)?.count(), 1);
            }
            // The invocation directory's own tree is never written.
            assert_eq!(std::fs::read_dir(&cwd)?.count(), 0);
        }
    }
    std::fs::remove_dir_all(&base)?;
    assert!(!base.exists());
    Ok(())
}

#[test]
fn receipt_root_guard_preserves_contained_and_explicit_outputs() -> TestResult {
    let base = unique_temp_workspace("receipt-root-positive-controls");
    std::fs::create_dir_all(&base)?;
    let _cleanup = Cleanup(base.clone());
    let cwd = base.join("cwd");
    let selected = base.join("selected");
    let outside = base.join("outside");
    for dir in [&cwd, &selected, &outside] {
        std::fs::create_dir_all(dir)?;
    }
    init_git_fixture_repo(&selected)?;
    let cache = base.join("cache");
    let cache = cache.to_str().ok_or("cache is not UTF-8")?;
    let output = receipt(&cwd, &selected, cache, None)?;
    assert_success(&output);
    let default = selected.join("target/ripr/receipts/g.json");
    let value: serde_json::Value = serde_json::from_slice(&std::fs::read(&default)?)?;
    assert_eq!(value["canonical_gap_id"], "g");
    std::fs::remove_dir_all(selected.join("target/ripr/receipts"))?;
    let contained = selected.join("contained-receipts");
    std::fs::create_dir_all(&contained)?;
    std::os::unix::fs::symlink(&contained, selected.join("target/ripr/receipts"))?;
    assert_success(&receipt(&cwd, &selected, cache, None)?);
    assert!(contained.join("g.json").is_file());
    // The invocation directory's own `target` tree is irrelevant now: a link
    // there redirects neither the default nor a relative `--out` (#17768),
    // which both resolve against the selected root.
    std::fs::remove_file(selected.join("target/ripr/receipts"))?;
    std::fs::create_dir_all(cwd.join("target/ripr"))?;
    std::os::unix::fs::symlink(&outside, cwd.join("target/ripr/receipts"))?;
    assert_success(&receipt(&cwd, &selected, cache, None)?);
    assert!(selected.join("target/ripr/receipts/g.json").is_file());
    for out in [PathBuf::from("chosen.json"), outside.join("chosen.json")] {
        let output = receipt(&cwd, &selected, cache, Some(&out))?;
        assert_success(&output);
        let written = if out.is_absolute() {
            out
        } else {
            selected.join(out)
        };
        let value: serde_json::Value = serde_json::from_slice(&std::fs::read(written)?)?;
        assert_eq!(value["canonical_gap_id"], "g");
    }
    assert!(!outside.join("g.json").exists());
    assert!(!cwd.join("chosen.json").exists());
    std::fs::remove_dir_all(&base)?;
    assert!(!base.exists());
    Ok(())
}
