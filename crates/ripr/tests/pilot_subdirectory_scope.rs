#![cfg(feature = "lang-rust")]

//! #16556: an explicitly narrow pilot root remains narrow, but its empty
//! ranking is an incomplete result rather than a clean one. The same fixture
//! contrasts implicit root correction, correct-root gap ranking, and a
//! genuinely clean correct-root control.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/printed_words.rs"]
mod printed_words;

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
            "ripr-pilot-scope space's-{}-{}",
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
        repo.git(&[
            "-c",
            "init.templateDir=",
            "init",
            "-q",
            "--initial-branch=main",
        ])?;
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
    assert_eq!(run.summary["actionable_seams_total_is_lower_bound"], false);
    for text in [&run.stdout, &run.md] {
        assert!(
            !text.contains("path-dependency graph status is unavailable"),
            "{case}: correct-root control leaked the narrow-root limitation: {text}"
        );
    }
}

fn recovery_words(command: &str, root: &Path) -> Result<Vec<String>, String> {
    let words = printed_words::printed_words(command)?;
    assert_eq!(words.len(), 6, "unexpected recovery arguments: {words:?}");
    assert_eq!(&words[..3], ["ripr", "pilot", "--root"]);
    assert_eq!(words[4], "--out");
    assert!(Path::new(&words[3]).is_absolute());
    assert_eq!(
        std::fs::canonicalize(&words[3]).map_err(|error| error.to_string())?,
        std::fs::canonicalize(root).map_err(|error| error.to_string())?,
        "recovery must bind the verified root, including host path spelling"
    );
    assert_eq!(
        Path::new(&words[5]),
        Path::new(&words[3]).join("target/ripr/pilot"),
        "recovery output must bind the same root"
    );
    Ok(words)
}

fn agent_status(root: &Path, cwd: &Path) -> Result<Value, String> {
    agent_status_below(root, cwd, None)
}

/// `ripr pilot` in `root`, finding no Git repository at or above `ceiling`.
fn pilot_below(root: &Path, ceiling: &Path) -> Result<Output, String> {
    Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .env("GIT_CEILING_DIRECTORIES", ceiling)
        // `--root .`: the temp dir may sit inside a checkout.
        .args(["pilot", "--root", "."])
        .output()
        .map_err(|error| error.to_string())
}

/// [`agent_status`] that finds no Git repository at or above `ceiling`.
fn agent_status_below(root: &Path, cwd: &Path, ceiling: Option<&Path>) -> Result<Value, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(cwd)
        .envs(ceiling.map(|ceiling| ("GIT_CEILING_DIRECTORIES", ceiling)))
        .args(["agent", "status", "--json", "--root"])
        .arg(root)
        .output()
        .map_err(|error| error.to_string())?;
    assert!(
        output.status.success(),
        "agent status failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())
}

#[test]
fn pilot_explicit_subdirectory_root_reports_incomplete_instead_of_clean() -> Result<(), String> {
    let repo = Repo::create(NO_TEST)?;
    let foreign = Repo::create(NO_TEST)?;
    let src = repo.root.join("src");

    // Seed the recovery destination with a real ranking from an older edit
    // at the same HEAD. A no-op recovery would still leave a nonempty report.
    let destination = repo.root.join("target/ripr/pilot");
    let saved_summary = destination.join("pilot-summary.json");
    let head = repo.git_output(&["rev-parse", "HEAD"])?;
    repo.write(
        "src/lib.rs",
        "//! Pricing helpers.\n\n/// Scale a unit price for a four-pack.\npub fn bundle_price(x: i32) -> i32 {\n    x * 4\n}\n",
    )?;
    let previous = pilot(&repo, &repo.root, &[], None, &destination)?;
    let previous_seam = &previous.summary["top_actionable_seams"][0];
    assert_eq!(previous_seam["file"], "src/lib.rs");
    assert_eq!(previous_seam["line"], 5);
    assert_eq!(previous_seam["owner"], "src/lib.rs::bundle_price");
    let stale_bytes = std::fs::read(&saved_summary).map_err(|error| error.to_string())?;
    repo.write("src/lib.rs", NEW_SRC)?;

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
    // The implicit root is canonical; the explicit one keeps its spelling.
    let folder = |run: &PilotRun| {
        std::fs::canonicalize(run.summary["root"].as_str().unwrap_or_default())
            .map_err(|error| error.to_string())
    };
    assert_eq!(
        folder(&implicit)?,
        folder(&correct)?,
        "implicit invocation must resolve to the same root as the correct-root control: {:#}",
        implicit.summary
    );

    // The explicit narrow root is preserved: it is not widened, but its empty
    // ranking is a typed incomplete result with a verified corrected-root
    // recovery, not a clean completion.
    let narrow_out = src.join("target/ripr/pilot");
    let narrow = pilot(
        &repo,
        &foreign.root,
        &["--root".to_string(), repo.path(&src)],
        None,
        &narrow_out,
    )?;
    assert!(
        narrow_out.join("pilot-summary.json").is_file(),
        "the default artifact path must bind under the explicitly selected narrow root"
    );
    assert_eq!(
        std::fs::read(&saved_summary).map_err(|error| error.to_string())?,
        stale_bytes,
        "the narrow run must not replace the workspace-root report"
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
    assert!(narrow.summary["next"]["after_snapshot_command"].is_null());
    assert!(narrow.summary["next"]["outcome_command"].is_null());
    assert!(
        narrow.summary["next"]
            .get("before_snapshot_command")
            .is_none()
    );
    assert_eq!(
        narrow.summary["actionable_seams_total_is_lower_bound"], true,
        "incomplete package attribution must not claim an exact total"
    );
    assert!(
        narrow.md.contains("Actionable seams: at least 0"),
        "Markdown must retain the same count limitation: {}",
        narrow.md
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
            && detail.contains("code and tests outside this directory were not analyzed")),
        "typed producer detail must name the failed scope/package attribution: {limitation:#}"
    );
    let recovery = limitation["recovery_command"].as_str().ok_or_else(|| {
        format!("missing verified corrected-root recovery command: {limitation:#}")
    })?;
    let words = recovery_words(recovery, &repo.root)?;
    let recovery_root = limitation["recovery_root"]
        .as_str()
        .ok_or_else(|| format!("missing structured recovery root: {limitation:#}"))?;
    assert_eq!(
        std::fs::canonicalize(recovery_root).map_err(|error| error.to_string())?,
        std::fs::canonicalize(&repo.root).map_err(|error| error.to_string())?
    );
    for text in [&narrow.stdout, &narrow.md] {
        assert!(
            text.to_lowercase().contains("analysis incomplete")
                && text.contains("producer_failure"),
            "terminal and Markdown must agree that analysis is incomplete: {text}"
        );
        assert!(
            text.contains(recovery),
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

    let original = std::fs::read_to_string(narrow_out.join("pilot-summary.json"))
        .map_err(|error| error.to_string())?;
    let mut changed: Value = serde_json::from_str(&original).map_err(|error| error.to_string())?;
    changed["analysis_scope"]["limitations"][0]["recovery_command"] =
        Value::String("echo forged-recovery-command".to_string());
    std::fs::write(
        narrow_out.join("pilot-summary.json"),
        serde_json::to_string_pretty(&changed).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    let reconstructed = agent_status(&src, &foreign.root)?;
    assert_eq!(reconstructed["next_command"]["command"], recovery);
    assert!(
        !reconstructed
            .to_string()
            .contains("forged-recovery-command"),
        "status must reconstruct recovery from the validated root fact: {reconstructed:#}"
    );
    for invalid_root in [
        Value::String(repo.path(&foreign.root)),
        Value::String(src_arg.clone()),
        Value::String(".".to_string()),
        Value::Null,
    ] {
        changed["analysis_scope"]["limitations"][0]["recovery_root"] = invalid_root;
        std::fs::write(
            narrow_out.join("pilot-summary.json"),
            serde_json::to_string_pretty(&changed).map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())?;
        let refused = agent_status(&src, &foreign.root)?;
        assert!(refused["next_command"].is_null(), "{refused:#}");
        assert!(
            refused["warnings"]
                .as_array()
                .is_some_and(|warnings| warnings
                    .iter()
                    .any(|warning| warning["kind"] == "pilot_scope_incomplete_no_repair_target")),
            "invalid recovery facts must keep the incomplete-scope stop: {refused:#}"
        );
    }
    std::fs::write(narrow_out.join("pilot-summary.json"), original)
        .map_err(|error| error.to_string())?;
    let restored = agent_status(&src, &foreign.root)?;
    assert_eq!(restored["next_command"]["command"], recovery);
    let recovered = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(&foreign.root)
        .args(&words[1..])
        .env("RIPR_PILOT_SEAM_BUDGET", "0")
        .output()
        .map_err(|error| error.to_string())?;
    assert!(
        recovered.status.success(),
        "printed recovery failed: {}\n{}",
        String::from_utf8_lossy(&recovered.stdout),
        String::from_utf8_lossy(&recovered.stderr)
    );
    let recovered_summary: Value = serde_json::from_str(
        &std::fs::read_to_string(repo.root.join("target/ripr/pilot/pilot-summary.json"))
            .map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    let seams = recovered_summary["top_actionable_seams"]
        .as_array()
        .ok_or("recovered pilot summary lacks ranked seams")?;
    assert_eq!(seams.len(), 1, "{recovered_summary:#}");
    assert_eq!(seams[0]["file"], "src/lib.rs");
    assert_eq!(seams[0]["line"], 2, "recovery reused the old ranking");
    assert_eq!(seams[0]["owner"], "src/lib.rs::dbl");
    assert_eq!(repo.git_output(&["rev-parse", "HEAD"])?, head);
    assert!(recovered_summary.get("analysis_status").is_none());
    assert!(
        !foreign
            .root
            .join("target/ripr/pilot/pilot-summary.json")
            .exists(),
        "the copied recovery must not write into the foreign working directory"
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
    // No Rust seam, but a real changed Rust path still needs package
    // attribution. Discovered TypeScript makes language routes Required.
    repo.write("src/lib.rs", "pub const VALUE: i32 = 1;\n")?;
    repo.write("src/view.ts", "export const value = 1;\n")?;
    // A compiled adapter is not enabled by the Rust-only default config.
    // Give the Required route an actual command in the full-feature build.
    let enabled = if cfg!(feature = "lang-typescript") {
        "[languages]\nenabled = [\"rust\", \"typescript\"]\n"
    } else {
        "[languages]\nenabled = [\"rust\"]\n"
    };
    repo.write("ripr.toml", enabled)?;
    repo.git(&["add", "src/lib.rs", "src/view.ts", "ripr.toml"])?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "commit-source"])?;
    repo.git(&["rm", "-q", "Cargo.toml"])?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "remove-manifest"])?;
    repo.write("src/lib.rs", "pub const VALUE: i32 = 2;\n")?;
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
    assert_eq!(run.summary["language_routes"]["state"], "required");
    assert_eq!(run.summary["actionable_seams_total"], 0);
    assert_eq!(run.summary["actionable_seams_total_is_lower_bound"], true);
    assert!(run.summary["next"]["repair_command"].is_null());
    assert!(run.summary["next"]["after_snapshot_command"].is_null());
    assert!(run.summary["next"]["outcome_command"].is_null());
    let route = &run.summary["language_routes"]["routes"][0];
    assert_eq!(route["language"], "typescript");
    assert_eq!(route["file_count"], 1);
    if cfg!(feature = "lang-typescript") {
        assert_eq!(route["enabled"], true);
        assert!(route["command"].is_string());
    }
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
        if let Some(command) = route["command"].as_str() {
            assert!(
                !text.contains(command),
                "a Required language route must not repeat the incomplete root: {text}"
            );
        }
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

    // The same zero-seam language route is useful after package attribution
    // is complete. Keep the changed constant uncommitted while restoring the
    // Cargo root, so this control exercises the same actual producer input.
    repo.write("Cargo.toml", CARGO_TOML)?;
    repo.git(&["add", "Cargo.toml"])?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "restore-manifest"])?;
    let correct_out = repo.root.join("required-route-correct-out");
    let correct = pilot(
        &repo,
        &repo.root,
        &["--root".to_string(), repo.path(&repo.root)],
        Some(&correct_out),
        &correct_out,
    )?;
    assert!(correct.summary.get("analysis_status").is_none());
    assert_eq!(correct.summary["language_routes"]["state"], "required");
    assert_eq!(
        correct.summary["actionable_seams_total_is_lower_bound"],
        false
    );
    if cfg!(feature = "lang-typescript") {
        let command = correct.summary["language_routes"]["routes"][0]["command"]
            .as_str()
            .ok_or_else(|| "correct root lost its useful TypeScript route".to_string())?;
        for text in [&correct.stdout, &correct.md] {
            assert!(
                text.contains(command),
                "complete scope must retain the useful required language route: {text}"
            );
        }
    }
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

#[test]
fn pilot_incomplete_nonempty_ranking_keeps_count_and_loop_limits() -> Result<(), String> {
    let repo = Repo::create(NO_TEST)?;
    // Called code no test reaches is a gap with no repair start, so the
    // manual follow-up is printed. The caller returns nothing to test.
    repo.write(
        "src/lib.rs",
        &format!("{NEW_SRC}\npub fn show(x: i32) {{\n    println!(\"{{}}\", dbl(x));\n}}\n"),
    )?;
    std::fs::create_dir(repo.root.join("broken")).map_err(|error| error.to_string())?;
    repo.write("broken/Cargo.toml", "[package\n")?;
    repo.write(
        "Cargo.toml",
        &format!("{CARGO_TOML}\n[dependencies]\nbroken = {{ path = \"broken\" }}\n"),
    )?;
    let out = repo.root.join("limited-out");
    let run = pilot(
        &repo,
        &repo.root,
        &["--root".to_string(), repo.path(&repo.root)],
        Some(&out),
        &out,
    )?;
    assert_eq!(run.summary["analysis_status"], "incomplete");
    let total = run.summary["actionable_seams_total"]
        .as_u64()
        .ok_or_else(|| format!("missing actionable total: {:#}", run.summary))?;
    assert!(total > 0, "the limited fixture must retain a real gap");
    assert_eq!(run.summary["actionable_seams_total_is_lower_bound"], true);
    assert!(run.summary["next"]["after_snapshot_command"].is_null());
    assert!(run.summary["next"]["outcome_command"].is_null());
    assert!(run.summary["next"].get("before_snapshot_command").is_none());
    assert!(
        run.summary["next"]["repair_command"].is_null(),
        "the nonempty control must exercise the manual follow-up: {:#}",
        run.summary
    );
    assert!(run.stdout.contains(&format!("at least {total}")));
    assert!(
        run.md
            .contains(&format!("Actionable seams: at least {total}"))
    );
    for text in [&run.stdout, &run.md] {
        assert!(
            text.contains("no snapshot comparison applies yet"),
            "{text}"
        );
        assert!(!text.contains("the empty ranking"), "{text}");
    }
    Ok(())
}

#[test]
fn pilot_changed_build_script_keeps_complete_package_attribution() -> Result<(), String> {
    let repo = Repo::create(NO_TEST)?;
    repo.write("src/lib.rs", OLD_SRC)?;
    repo.write(
        "build.rs",
        "fn main() { println!(\"cargo:rerun-if-changed=old\"); }\n",
    )?;
    repo.git(&["add", "build.rs"])?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "add-build-script"])?;
    repo.write(
        "build.rs",
        "fn main() { println!(\"cargo:rerun-if-changed=new\"); }\n",
    )?;
    assert_eq!(
        repo.git_output(&["status", "--porcelain"])?,
        " M build.rs\n"
    );
    let out = repo.root.join("build-script-out");
    let run = pilot(
        &repo,
        &repo.root,
        &["--root".to_string(), repo.path(&repo.root)],
        Some(&out),
        &out,
    )?;
    assert!(
        run.summary.get("analysis_status").is_none(),
        "a build script belongs to its Cargo package even outside the seam inventory: {:#}",
        run.summary
    );
    assert_eq!(run.summary["actionable_seams_total_is_lower_bound"], false);
    Ok(())
}

/// #20892: pilot does not rank a build script, so a change there is not "no
/// test to add"; the close names a `ripr check` that reports it. A run that
/// analyzed no Rust gives the same command, and with Rust disabled the scope
/// line does not say Rust gaps were ranked.
#[test]
fn pilot_build_script_change_points_to_the_check_that_reports_it() -> Result<(), String> {
    const CLEAN: &str = "so there is no test to add";
    const POINTER: &str = "but it did not check your changed Rust code: run `ripr check --root ";
    let repo = Repo::create(NO_TEST)?;
    let out = repo.root.join("target/build-script-close");
    let args = ["--root".to_string(), repo.path(&repo.root)];
    let run = || pilot(&repo, &repo.root, &args, Some(&out), &out);

    repo.write("src/lib.rs", "pub fn a() {}\n")?;
    repo.write("build.rs", "fn main() {}\n")?;
    repo.git(&["add", "-A"])?;
    repo.git(&["commit", "-q", "--no-gpg-sign", "-m", "build script"])?;

    // Control: a comment in a file pilot analyzes keeps the ordinary close.
    repo.write("src/lib.rs", "// note\npub fn a() {}\n")?;
    let control = run()?;
    assert!(control.stdout.contains(CLEAN), "{}", control.stdout);
    assert!(!control.stdout.contains(POINTER), "{}", control.stdout);
    repo.write("src/lib.rs", "pub fn a() {}\n")?;

    repo.write("build.rs", "fn main() {\n    println!(\"x\");\n}\n")?;
    let changed = run()?;
    for text in [&changed.stdout, &changed.md] {
        assert!(!text.contains(CLEAN), "{text}");
        assert!(text.contains(POINTER), "{text}");
    }
    let command = changed
        .stdout
        .split_once(POINTER)
        .and_then(|(_, rest)| rest.split_once("` and follow"))
        .map(|(arguments, _)| format!("ripr check --root {arguments}"))
        .ok_or_else(|| changed.stdout.clone())?;
    let words = printed_words::printed_words(&command)?;
    let check = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(&repo.root)
        .args(&words[1..])
        .output()
        .map_err(|error| error.to_string())?;
    let check = String::from_utf8_lossy(&check.stdout);
    assert!(check.contains("build.rs:"), "{command}: {check}");

    // The library is gone, so the run analyzes no Rust at all.
    repo.git(&["rm", "-q", "src/lib.rs"])?;
    repo.git(&[
        "commit",
        "-q",
        "--no-gpg-sign",
        "-m",
        "no library",
        "--",
        "src/lib.rs",
    ])?;
    let nothing = run()?;
    assert_eq!(
        nothing.summary["analysis_scope"]["limited_scope"], "no_source_analyzed",
        "{:#}",
        nothing.summary
    );
    for text in [&nothing.stdout, &nothing.md] {
        assert!(text.contains(POINTER), "{text}");
        assert!(text.contains("If this is the wrong directory"), "{text}");
    }

    // Another language can only be switched on where the build has one (#20634).
    if !cfg!(feature = "lang-python") {
        return Ok(());
    }
    repo.write("ripr.toml", "[languages]\nenabled = [\"python\"]\n")?;
    let disabled = run()?;
    for text in [&disabled.stdout, &disabled.md] {
        assert!(!text.contains("rank first"), "{text}");
        assert!(text.contains("Rust is not enabled"), "{text}");
        assert!(!text.contains(POINTER), "{text}");
    }
    Ok(())
}

/// #20253: a run that analyzed no Rust is not a clean result, and says why.
/// No Git and no manifest unless a case adds one.
#[test]
fn pilot_that_analyzed_no_code_is_not_a_clean_result() -> Result<(), String> {
    const CLEAN: &str = "No gap was found, so there is no test to add";
    const NOT_RANKED: &str = "pilot found no library or program source among";
    const GENERATED: &str = "Rust skipped as generated or vendored: src/lib.rs";
    const CHECKED: &str = "Rust code it checked";
    const SOURCE: &str = "pub fn a() -> u8 {\n    1\n}\n";
    const GENERATED_SOURCE: &str =
        "// @generated by tool. DO NOT EDIT.\npub fn a() -> u8 {\n    1\n}\n";
    const OPT_IN: &[u8] = b"[analysis]\nproduction_like_targets = [\"tests/gen_x.rs\"]\n";
    const TEST: &str = "#[test]\nfn exact() {\n    assert_eq!(subscope::a(), 1);\n}\n";
    struct Case {
        name: &'static str,
        files: Vec<(&'static str, &'static [u8])>,
        /// The reason pilot gives when it analyzed no Rust.
        reason: Option<&'static str>,
        /// Whether that run carries the incomplete marker.
        marked: bool,
        gaps: usize,
        clean: bool,
    }
    fn case(name: &'static str, files: &[(&'static str, &'static [u8])]) -> Case {
        Case {
            name,
            files: files.to_vec(),
            reason: Some(NOT_RANKED),
            marked: true,
            gaps: 0,
            clean: false,
        }
    }
    let cases = [
        case("stray", &[("x.rs", SOURCE.as_bytes())]),
        case(
            "examples-only",
            &[
                ("Cargo.toml", CARGO_TOML.as_bytes()),
                ("examples/e.rs", SOURCE.as_bytes()),
            ],
        ),
        case(
            "xtask-only",
            &[
                ("Cargo.toml", b"[workspace]\nmembers = [\"xtask\"]\n"),
                ("xtask/Cargo.toml", CARGO_TOML.as_bytes()),
                ("xtask/src/main.rs", b"fn main() {}\n"),
            ],
        ),
        Case {
            reason: Some(GENERATED),
            ..case(
                "generated-only",
                &[
                    ("Cargo.toml", CARGO_TOML.as_bytes()),
                    ("src/lib.rs", GENERATED_SOURCE.as_bytes()),
                ],
            )
        },
        Case {
            reason: Some("Rust skipped as generated or vendored: src/api_generated.rs"),
            ..case(
                "skipped-by-name",
                &[
                    ("Cargo.toml", CARGO_TOML.as_bytes()),
                    ("src/api_generated.rs", SOURCE.as_bytes()),
                ],
            )
        },
        case(
            "stray-and-typescript",
            &[
                ("x.rs", SOURCE.as_bytes()),
                ("a.ts", b"export const a = 1;\n"),
            ],
        ),
        // #21095: an opted-in test target is ranked, so its generated marker
        // is the reason nothing was; without the marker it is ranked.
        Case {
            reason: Some("Rust skipped as generated or vendored: tests/gen_x.rs"),
            ..case(
                "opted-in-generated",
                &[
                    ("Cargo.toml", CARGO_TOML.as_bytes()),
                    ("tests/gen_x.rs", GENERATED_SOURCE.as_bytes()),
                    ("ripr.toml", OPT_IN),
                ],
            )
        },
        Case {
            reason: None,
            marked: false,
            gaps: 1,
            ..case(
                "opted-in-hand-written",
                &[
                    ("Cargo.toml", CARGO_TOML.as_bytes()),
                    ("tests/gen_x.rs", SOURCE.as_bytes()),
                    ("ripr.toml", OPT_IN),
                ],
            )
        },
        // The parse-limit disclosure already marks the run.
        Case {
            reason: None,
            marked: false,
            ..case("stray-declined", &[("x.rs", b"\xff\xfepub fn a() {}\n")])
        },
        Case {
            reason: None,
            marked: false,
            ..case(
                "rust-disabled",
                &[
                    ("x.rs", SOURCE.as_bytes()),
                    ("ripr.toml", b"[languages]\nenabled = [\"python\"]\n"),
                ],
            )
        },
        Case {
            reason: None,
            marked: false,
            gaps: 1,
            ..case("under-src", &[("src/x.rs", SOURCE.as_bytes())])
        },
        Case {
            reason: None,
            marked: false,
            clean: true,
            ..case(
                "covered",
                &[
                    ("Cargo.toml", CARGO_TOML.as_bytes()),
                    ("src/lib.rs", SOURCE.as_bytes()),
                    ("tests/t.rs", TEST.as_bytes()),
                ],
            )
        },
        Case {
            reason: None,
            marked: false,
            clean: true,
            ..case(
                "empty-lib",
                &[("Cargo.toml", CARGO_TOML.as_bytes()), ("src/lib.rs", b"")],
            )
        },
    ];
    let base = Repo {
        root: std::env::temp_dir().join(format!("ripr-pilot-nothing-{}", std::process::id())),
    };
    for Case {
        name,
        files,
        reason,
        marked,
        gaps,
        clean,
    } in cases
    {
        // The Rust-only build has no other language to read (#20634).
        let is_read = match name {
            "stray-and-typescript" => cfg!(feature = "lang-typescript"),
            "rust-disabled" => cfg!(feature = "lang-python"),
            _ => true,
        };
        if !is_read {
            continue;
        }
        let root = base.root.join(name);
        for (path, bytes) in &files {
            let path = root.join(path);
            let parent = path.parent().ok_or("fixture path has a parent")?;
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            std::fs::write(path, bytes).map_err(|error| error.to_string())?;
        }
        let output = pilot_below(&root, &base.root)?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert_eq!(output.status.code(), Some(0), "{name}: {stdout}");
        let out = root.join("target/ripr/pilot");
        let md = std::fs::read_to_string(out.join("pilot-summary.md")).map_err(|error| {
            format!(
                "{name}: {error}: {stdout}\n{}",
                String::from_utf8_lossy(&output.stderr)
            )
        })?;
        let summary: Value = serde_json::from_str(
            &std::fs::read_to_string(out.join("pilot-summary.json"))
                .map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())?;
        assert_eq!(
            summary["top_actionable_seams"].as_array().map(Vec::len),
            Some(gaps),
            "{name}: {summary:#}"
        );
        assert_eq!(
            summary["analysis_scope"]["limited_scope"].as_str(),
            marked.then_some("no_source_analyzed"),
            "{name}: {summary:#}"
        );
        assert_eq!(
            summary["analysis_status"].as_str(),
            marked.then_some("incomplete"),
            "{name}: {summary:#}"
        );
        // Markdown puts the path in a code span; compare it as terminal text.
        let md_text = md.replace(": `src/lib.rs`", ": src/lib.rs");
        for text in [stdout.as_ref(), md_text.as_str()] {
            for known in [NOT_RANKED, GENERATED] {
                assert_eq!(
                    text.contains(known),
                    reason == Some(known),
                    "{name}: {text}"
                );
            }
            if reason.is_some() {
                assert!(!text.contains(CHECKED), "{name}: {text}");
                assert!(!text.contains("No gap was found"), "{name}: {text}");
                assert!(!text.contains("Actionable seams"), "{name}: {text}");
            }
        }
        assert_eq!(
            md.contains("vendored: `src/lib.rs`"),
            reason == Some(GENERATED),
            "{name}: {md}"
        );
        assert_eq!(stdout.contains(CLEAN), clean, "{name}: {stdout}");
        if name == "stray-and-typescript" {
            assert!(stdout.contains("typescript: 1 file"), "{stdout}");
        }
        assert_eq!(
            stdout.contains("handwritten_files") && md.contains("handwritten_files"),
            name == "skipped-by-name",
            "{name}: {stdout}"
        );
        if name == "stray-declined" {
            assert!(stdout.contains("declined by a parse limit"), "{stdout}");
            assert!(!stdout.contains("No gap was found"), "{stdout}");
        }
        if let Some(reason) = reason {
            assert_eq!(summary["actionable_seams_total_is_lower_bound"], true);
            assert!(summary["next"]["after_snapshot_command"].is_null());
            assert!(summary["next"]["outcome_command"].is_null());
            // Status messages are Markdown: the path is a code span.
            let status_reason = reason.split_once("vendored: ").map_or_else(
                || reason.to_string(),
                |(start, path)| format!("{start}vendored: `{path}`"),
            );
            let status = agent_status_below(&root, &root, Some(&base.root))?;
            assert!(status["next_command"].is_null(), "{status:#}");
            // #21095: outside Git the TypeScript route is blocked, and status
            // gives pilot's own next step until the root is a work tree.
            let blocked = |status: &Value| {
                status["warnings"].as_array().and_then(|warnings| {
                    warnings
                        .iter()
                        .find(|warning| warning["kind"] == "pilot_check_blocked_no_repair_target")
                        .and_then(|warning| warning["message"].as_str().map(str::to_string))
                })
            };
            let message = blocked(&status);
            assert_eq!(
                message.is_some(),
                name == "stray-and-typescript",
                "{name}: {status:#}"
            );
            if let Some(message) = message {
                let step = message
                    .split_once("cannot run yet: ")
                    .map(|(_, step)| step)
                    .ok_or("the warning carries pilot's step")?;
                assert!(step.contains("--diff PATH"), "{message}");
                assert!(stdout.contains(step), "{step}: {stdout}");
                let repo = Repo { root: root.clone() };
                repo.git(&["init", "-q"])?;
                assert_eq!(
                    blocked(&agent_status_below(&root, &root, Some(&base.root))?),
                    None
                );
            }
            assert!(
                status["warnings"]
                    .as_array()
                    .is_some_and(|warnings| warnings.iter().any(|warning| {
                        warning["kind"] == "pilot_found_no_code_to_analyze"
                            && warning["message"]
                                .as_str()
                                .is_some_and(|message| message.contains(&status_reason))
                    })),
                "{name}: {status:#}"
            );
        }
    }
    Ok(())
}

/// #21095: a blocked `ripr check` route must not hide pilot's other reasons.
/// With Rust left out of `[languages]` and no Git repository, status gives
/// both steps; inside a repository only the language step is left of the two.
/// Another language can only be the one listed where the build has one (#20634).
#[cfg(feature = "lang-python")]
#[test]
fn status_outside_git_still_says_rust_is_switched_off() -> Result<(), String> {
    let repo = Repo {
        root: std::env::temp_dir().join(format!("ripr-status-rust-off-{}", std::process::id())),
    };
    std::fs::create_dir_all(repo.root.join("src")).map_err(|error| error.to_string())?;
    for (path, text) in [
        ("Cargo.toml", CARGO_TOML),
        ("src/lib.rs", "pub fn a() -> u8 {\n    1\n}\n"),
        ("a.py", "def f(x):\n    return x + 1\n"),
        ("ripr.toml", "[languages]\nenabled = [\"python\"]\n"),
    ] {
        repo.write(path, text)?;
    }
    let kinds = || -> Result<Vec<String>, String> {
        let output = pilot_below(&repo.root, &std::env::temp_dir())?;
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        let status = agent_status_below(&repo.root, &repo.root, Some(&std::env::temp_dir()))?;
        assert!(status["next_command"].is_null(), "{status:#}");
        Ok(status["warnings"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|warning| warning["kind"].as_str().map(str::to_string))
            .collect())
    };
    let outside = kinds()?;
    for kind in [
        "pilot_check_blocked_no_repair_target",
        "pilot_rust_excluded_no_repair_target",
    ] {
        assert!(outside.iter().any(|found| found == kind), "{outside:?}");
    }
    repo.git(&["init", "-q"])?;
    let inside = kinds()?;
    assert!(
        inside
            .iter()
            .any(|found| found == "pilot_rust_excluded_no_repair_target")
            && !inside
                .iter()
                .any(|found| found == "pilot_check_blocked_no_repair_target"),
        "{inside:?}"
    );
    Ok(())
}
