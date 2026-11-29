#![cfg(feature = "lang-rust")]

//! #16556: an explicitly narrow pilot root remains narrow, but its empty
//! ranking is an incomplete result rather than a clean one. The same fixture
//! contrasts implicit root correction, correct-root gap ranking, and a
//! genuinely clean correct-root control.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

const CARGO_TOML: &str =
    "[package]\nname = \"subscope\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
const OLD_SRC: &str = "pub fn dbl(x: i32) -> i32 {\n    x * 2\n}\n";
const NEW_SRC: &str = "pub fn dbl(x: i32) -> i32 {\n    x * 3\n}\n";
const GRIPPING_TEST: &str =
    "use subscope::dbl;\n\n#[test]\nfn exact() {\n    assert_eq!(dbl(2), 6);\n}\n";
const NO_TEST: &str = "";

struct Repo {
    root: PathBuf,
}

impl Repo {
    fn create(test: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-pilot-subdirectory-scope-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        std::fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
        let repo = Self { root };
        repo.write(".gitignore", "/target/\n")?;
        repo.write("Cargo.toml", CARGO_TOML)?;
        repo.write("src/lib.rs", OLD_SRC)?;
        repo.write("tests/t.rs", test)?;
        repo.git(&["-c", "init.templateDir=", "init", "-q"])?;
        repo.git(&["config", "user.email", "ripr@example.invalid"])?;
        repo.git(&["config", "user.name", "RIPR Test"])?;
        repo.git(&["config", "commit.gpgSign", "false"])?;
        repo.git(&["add", "-A"])?;
        repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "base"])?;
        // The analyzed change stays uncommitted. Pilot and the printed check
        // recovery then read the same live diff without relying on a remote.
        repo.write("src/lib.rs", NEW_SRC)?;
        assert_eq!(
            repo.git_output(&["status", "--porcelain"])?,
            " M src/lib.rs\n",
            "fixture setup must create exactly the production-code change"
        );
        assert_eq!(
            std::fs::read_to_string(repo.root.join("src/lib.rs"))
                .map_err(|error| error.to_string())?,
            NEW_SRC,
            "fixture setup must retain the changed predicate"
        );
        Ok(repo)
    }

    fn write(&self, path: &str, text: &str) -> Result<(), String> {
        std::fs::write(self.root.join(path), text).map_err(|error| error.to_string())
    }

    fn git(&self, args: &[&str]) -> Result<(), String> {
        let output = Command::new("git")
            .current_dir(&self.root)
            .args(args)
            .output()
            .map_err(|error| error.to_string())?;
        if output.status.success() {
            Ok(())
        } else {
            Err(format!(
                "git {args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            ))
        }
    }

    fn git_output(&self, args: &[&str]) -> Result<String, String> {
        let output = Command::new("git")
            .current_dir(&self.root)
            .args(args)
            .output()
            .map_err(|error| error.to_string())?;
        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).into_owned())
        } else {
            Err(format!(
                "git {args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            ))
        }
    }

    fn path(&self, path: &Path) -> String {
        path.display().to_string()
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

struct PilotRun {
    stdout: String,
    md: String,
    summary: Value,
}

fn pilot(
    _repo: &Repo,
    cwd: &Path,
    args: &[String],
    out: Option<&Path>,
    artifacts_out: &Path,
) -> Result<PilotRun, String> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ripr"));
    command.current_dir(cwd).arg("pilot").args(args);
    if let Some(out) = out {
        command.arg("--out").arg(out);
    }
    let output: Output = command
        .arg("--timeout-ms")
        .arg("5000")
        .env("RIPR_PILOT_SEAM_BUDGET", "0")
        .output()
        .map_err(|error| error.to_string())?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    if !output.status.success() {
        return Err(format!("pilot failed: {stdout}\n{stderr}"));
    }
    let summary_text = std::fs::read_to_string(artifacts_out.join("pilot-summary.json"))
        .map_err(|error| error.to_string())?;
    let summary: Value = serde_json::from_str(&summary_text).map_err(|error| error.to_string())?;
    let md = std::fs::read_to_string(artifacts_out.join("pilot-summary.md"))
        .map_err(|error| error.to_string())?;
    assert_eq!(
        summary["current_change"]["state"], "changed",
        "fixture must make the changed production file visible to pilot: {summary:#}"
    );
    assert!(
        stdout.contains("Inspected:"),
        "terminal output must be the human pilot summary: {stdout}"
    );
    Ok(PilotRun {
        stdout,
        md,
        summary,
    })
}

fn assert_complete_gap(run: &PilotRun, case: &str) {
    assert!(
        run.summary["top_actionable_seams"]
            .as_array()
            .is_some_and(|seams| !seams.is_empty()),
        "{case}: correct-root control must rank the real gap: {:#}",
        run.summary
    );
    assert_ne!(
        run.summary.get("analysis_status").and_then(Value::as_str),
        Some("incomplete"),
        "{case}: correct-root control must not inherit the narrow-root limitation: {:#}",
        run.summary
    );
    for text in [&run.stdout, &run.md] {
        assert!(
            !text.contains("path-dependency graph status is unavailable"),
            "{case}: correct-root control leaked the narrow-root limitation: {text}"
        );
    }
}

#[test]
fn pilot_explicit_subdirectory_root_reports_incomplete_instead_of_clean() -> Result<(), String> {
    let repo = Repo::create(NO_TEST)?;
    let src = repo.root.join("src");

    // Correct-root positive control: the same changed predicate is a real gap.
    let correct_out = repo.root.join("correct-out");
    let correct = pilot(
        &repo,
        &repo.root,
        &["--root".to_string(), repo.path(&repo.root)],
        Some(&correct_out),
        &correct_out,
    )?;
    assert_complete_gap(&correct, "explicit correct root");

    // Implicit invocation from the subdirectory follows the established
    // upward root policy and therefore agrees with the correct-root control.
    let implicit_out = repo.root.join("implicit-out");
    let implicit = pilot(&repo, &src, &[], Some(&implicit_out), &implicit_out)?;
    assert_complete_gap(&implicit, "implicit subdirectory");
    assert_eq!(
        implicit.summary["root"], correct.summary["root"],
        "implicit invocation must resolve to the same root as the correct-root control: {:#}",
        implicit.summary
    );

    // The explicit narrow root is preserved: it is not widened, but its empty
    // ranking is a typed incomplete result with a verified corrected-root
    // recovery, not a clean completion.
    let narrow_out = src.join("target/ripr/pilot");
    let narrow = pilot(
        &repo,
        Path::new("/"),
        &["--root".to_string(), repo.path(&src)],
        None,
        &narrow_out,
    )?;
    assert!(
        narrow_out.join("pilot-summary.json").is_file(),
        "the default artifact path must bind under the explicitly selected narrow root"
    );
    assert!(
        !repo
            .root
            .join("target/ripr/pilot/pilot-summary.json")
            .exists(),
        "the narrow run must not write its summary at the unselected workspace root"
    );
    assert_eq!(
        narrow.summary["root"], narrow.summary["analysis_scope"]["selected_root"],
        "JSON must retain the explicit selected root: {:#}",
        narrow.summary
    );
    assert_eq!(
        narrow.summary["analysis_scope"]["executed_root"],
        narrow.summary["analysis_scope"]["selected_root"],
        "the explicit root must not be widened: {:#}",
        narrow.summary
    );
    assert_eq!(
        narrow.summary["analysis_status"], "incomplete",
        "the narrow explicit root must not report completed analysis: {:#}",
        narrow.summary
    );
    assert!(
        narrow.summary["top_actionable_seams"]
            .as_array()
            .is_some_and(Vec::is_empty),
        "the narrow root remains narrow and cannot rank the repo-root gap: {:#}",
        narrow.summary
    );
    let limitation = &narrow.summary["analysis_scope"]["limitations"][0];
    assert_eq!(limitation["kind"], "producer_failure", "{limitation:#}");
    assert_eq!(
        limitation["producer_stage"], "language_adapter",
        "{limitation:#}"
    );
    assert!(
        limitation["detail"].as_str().is_some_and(|detail| detail
            .contains("path-dependency graph is unavailable")
            && detail.contains("reverse-dependency scope expansion did not run")),
        "typed producer detail must name the failed scope/package attribution: {limitation:#}"
    );
    let recovery = limitation["recovery_command"].as_str().ok_or_else(|| {
        format!("missing verified corrected-root recovery command: {limitation:#}")
    })?;
    let repo_root = repo.path(&repo.root);
    assert!(
        recovery.contains(&format!("ripr pilot --root {repo_root}")),
        "recovery must use the verified ancestor root, not the narrow root: {recovery}"
    );
    assert!(
        recovery.contains(&format!("--out {repo_root}/target/ripr/pilot")),
        "recovery artifacts must bind to the corrected root: {recovery}"
    );
    for text in [&narrow.stdout, &narrow.md] {
        assert!(
            text.to_lowercase().contains("analysis incomplete")
                && text.contains("producer_failure"),
            "terminal and Markdown must agree that analysis is incomplete: {text}"
        );
        assert!(
            text.contains(&repo_root) && text.contains("ripr pilot --root"),
            "both human surfaces must carry the corrected-root command: {text}"
        );
        assert!(
            !text.contains("No gap was found, so there is no test to add"),
            "the incomplete narrow result must withhold the clean close: {text}"
        );
    }

    // The reported opt-out spelling is explicit too: running from `src` with
    // `--root .` keeps `.` as the selected/executed root instead of widening it.
    let dot_out = repo.root.join("narrow-dot-out");
    let dot = pilot(
        &repo,
        &src,
        &["--root".to_string(), ".".to_string()],
        Some(&dot_out),
        &dot_out,
    )?;
    assert_eq!(
        dot.summary["root"], ".",
        "the literal `--root .` opt-out must retain the selected spelling: {:#}",
        dot.summary
    );
    assert_eq!(
        dot.summary["analysis_scope"]["selected_root"], ".",
        "the literal `--root .` opt-out must be the scope root: {:#}",
        dot.summary
    );
    assert_eq!(
        dot.summary["analysis_scope"]["executed_root"], ".",
        "the literal `--root .` opt-out must not be widened: {:#}",
        dot.summary
    );
    assert_eq!(
        dot.summary["analysis_status"], "incomplete",
        "the literal `--root .` narrow case must be incomplete: {:#}",
        dot.summary
    );

    let json_out = repo.root.join("narrow-json-out");
    let src_arg = repo.path(&src);
    let json_out_arg = repo.path(&json_out);
    let json_output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(&repo.root)
        .args([
            "pilot",
            "--root",
            &src_arg,
            "--out",
            &json_out_arg,
            "--timeout-ms",
            "5000",
            "--format",
            "json",
        ])
        .env("RIPR_PILOT_SEAM_BUDGET", "0")
        .output()
        .map_err(|error| error.to_string())?;
    assert!(
        json_output.status.success(),
        "JSON narrow run failed:\n{}\n{}",
        String::from_utf8_lossy(&json_output.stdout),
        String::from_utf8_lossy(&json_output.stderr)
    );
    let stdout_json = String::from_utf8_lossy(&json_output.stdout).into_owned();
    let saved_json = std::fs::read_to_string(json_out.join("pilot-summary.json"))
        .map_err(|error| error.to_string())?;
    assert_eq!(
        stdout_json, saved_json,
        "JSON stdout and the saved summary must be the same document"
    );
    assert!(
        stdout_json.contains("\"analysis_status\": \"incomplete\""),
        "JSON stdout must agree that the narrow run is incomplete: {stdout_json}"
    );
    let status_output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(&repo.root)
        .args(["agent", "status", "--root", &src_arg])
        .output()
        .map_err(|error| error.to_string())?;
    let status_text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&status_output.stdout),
        String::from_utf8_lossy(&status_output.stderr)
    );
    assert!(
        status_output.status.success(),
        "agent status failed: {status_text}"
    );
    assert!(
        status_text.contains(recovery),
        "agent status must offer the verified root-correct recovery instead of bootstrapping the narrow command.\nrecovery: {recovery}\nstatus:\n{status_text}"
    );
    assert!(
        !status_text.contains(&format!("ripr pilot --root {src_arg} --out")),
        "agent status must not recommend rerunning the known-vacuous narrow command: {status_text}"
    );

    let check_output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(&repo.root)
        .args([
            "check",
            "--root",
            &src_arg,
            "--worktree",
            "--format",
            "json",
        ])
        .output()
        .map_err(|error| error.to_string())?;
    assert!(
        check_output.status.success(),
        "narrow check control failed:\n{}\n{}",
        String::from_utf8_lossy(&check_output.stdout),
        String::from_utf8_lossy(&check_output.stderr)
    );
    let check_json: Value = serde_json::from_slice(&check_output.stdout)
        .map_err(|error| format!("narrow check stdout is not JSON: {error}"))?;
    assert_eq!(
        check_json["analysis_outcome"]["analysis_complete"], false,
        "the existing Check incomplete-outcome behavior must remain explicit: {check_json:#}"
    );
    assert_eq!(
        check_json["analysis_outcome"]["outcome"]["kind"], "partial_with_limitations",
        "the existing Check outcome kind must remain typed rather than clean: {check_json:#}"
    );
    assert!(
        check_json["analysis_outcome"]["outcome"]["limitations"]
            .as_array()
            .is_some_and(|limitations| limitations.iter().any(|limitation| {
                limitation["kind"] == "producer_failure"
                    && limitation["bounded_detail"].as_str().is_some_and(|detail| {
                        detail.contains("path-dependency graph is unavailable")
                    })
            })),
        "Check must keep the same typed producer limitation Pilot now projects: {check_json:#}"
    );

    std::fs::write(
        repo.root.join("ripr.toml"),
        "[languages]\nenabled = [\"python\"]\n",
    )
    .map_err(|error| error.to_string())?;
    let rust_disabled_out = repo.root.join("rust-disabled-out");
    let rust_disabled = pilot(
        &repo,
        &repo.root,
        &["--root".to_string(), repo.path(&src)],
        Some(&rust_disabled_out),
        &rust_disabled_out,
    )?;
    assert!(
        rust_disabled.summary.get("analysis_status").is_none(),
        "disabling Rust must not inherit the Rust package-expansion limitation: {:#}",
        rust_disabled.summary
    );
    Ok(())
}

#[test]
fn pilot_subdirectory_without_verified_cargo_ancestor_records_no_recovery_command()
-> Result<(), String> {
    let repo = Repo::create(NO_TEST)?;
    repo.git(&["add", "src/lib.rs"])?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "commit-source"])?;
    repo.git(&["rm", "-q", "Cargo.toml"])?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "remove-manifest"])?;
    repo.write("src/lib.rs", "// changed comment without a seam\n")?;
    assert_eq!(
        repo.git_output(&["status", "--porcelain"])?,
        " M src/lib.rs\n",
        "manifestless fixture must keep exactly the changed Rust file uncommitted"
    );

    let src = repo.root.join("src");
    let out = src.join("target/ripr/pilot");
    let run = pilot(
        &repo,
        &repo.root,
        &["--root".to_string(), repo.path(&src)],
        None,
        &out,
    )?;
    assert_eq!(
        run.summary["analysis_status"], "incomplete",
        "the manifestless narrow root is still incomplete: {:#}",
        run.summary
    );
    assert!(
        run.summary["analysis_scope"]["limitations"][0]["recovery_command"].is_null(),
        "a Git ancestor without a Cargo manifest is not a verified root-correct pilot command: {:#}",
        run.summary
    );
    for text in [&run.stdout, &run.md] {
        assert!(
            text.to_lowercase()
                .contains("no verified ancestor-root command applies"),
            "both human surfaces must keep the honest limitation rather than inventing a recovery: {text}"
        );
        assert!(
            !text.contains("corrected root verified; rerun:"),
            "the manifestless ancestor must not be printed as a verified corrected root: {text}"
        );
    }

    let src_arg = repo.path(&src);
    let status_output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(&repo.root)
        .args(["agent", "status", "--root", &src_arg])
        .output()
        .map_err(|error| error.to_string())?;
    let status_text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&status_output.stdout),
        String::from_utf8_lossy(&status_output.stderr)
    );
    assert!(
        status_output.status.success(),
        "agent status failed: {status_text}"
    );
    assert!(
        status_text.contains("could not verify an ancestor-root recovery command"),
        "agent status must carry the explicit no-verified-recovery limitation: {status_text}"
    );
    assert!(
        !status_text.contains("correct_pilot_scope"),
        "agent status must not manufacture a corrected-root step without a verified command: {status_text}"
    );

    // A malformed/incomplete consumer artifact must fail closed the same way:
    // `analysis_status` is authoritative even when its limitations array is
    // missing, rather than falling through to the known narrow bootstrap.
    let summary_path = out.join("pilot-summary.json");
    let mut malformed: Value = serde_json::from_str(
        &std::fs::read_to_string(&summary_path).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    malformed
        .as_object_mut()
        .ok_or_else(|| "pilot summary is not an object".to_string())?
        .remove("analysis_scope");
    std::fs::write(
        &summary_path,
        serde_json::to_string_pretty(&malformed).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    let malformed_status = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(&repo.root)
        .args(["agent", "status", "--root", &src_arg])
        .output()
        .map_err(|error| error.to_string())?;
    let malformed_text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&malformed_status.stdout),
        String::from_utf8_lossy(&malformed_status.stderr)
    );
    assert!(
        malformed_status.status.success(),
        "agent status failed for malformed incomplete summary: {malformed_text}"
    );
    assert!(
        malformed_text.contains("could not verify an ancestor-root recovery command"),
        "agent status must fail closed when incomplete summary detail is missing: {malformed_text}"
    );
    assert!(
        !malformed_text.contains(&format!("ripr pilot --root {src_arg} --out")),
        "missing limitation detail must not fall through to the narrow bootstrap: {malformed_text}"
    );
    Ok(())
}

#[test]
fn pilot_correct_root_genuinely_clean_control_reports_clean() -> Result<(), String> {
    let repo = Repo::create(GRIPPING_TEST)?;
    let out = repo.root.join("clean-out");
    let run = pilot(
        &repo,
        &repo.root,
        &["--root".to_string(), repo.path(&repo.root)],
        Some(&out),
        &out,
    )?;
    assert!(
        run.summary["top_actionable_seams"]
            .as_array()
            .is_some_and(Vec::is_empty),
        "clean control setup must leave no actionable gap: {:#}",
        run.summary
    );
    assert_ne!(
        run.summary.get("analysis_status").and_then(Value::as_str),
        Some("incomplete"),
        "clean control must not be reclassified as incomplete merely because no gap ranked: {:#}",
        run.summary
    );
    assert!(
        run.stdout
            .contains("No gap was found, so there is no test to add"),
        "the genuine clean control must keep the existing terminal clean close:\n{}",
        run.stdout
    );
    assert!(
        run.md
            .contains("No actionable seam was ranked by the default pilot policy.")
            && !run.md.contains("analysis incomplete"),
        "the genuine clean control must keep its existing successful Markdown result:\n{}",
        run.md
    );
    Ok(())
}
