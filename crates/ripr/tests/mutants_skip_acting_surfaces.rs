//! #20502: the commands that act on a gap honor `#[mutants::skip]`.
//!
//! `ripr check` withheld an opted-out owner's findings while the gate blocked
//! on it, review comments and pilot named it, and repair started on it. Each
//! test runs the same change twice, with and without the attribute, so the
//! plain run shows the surface does act on this gap and the skipped run shows
//! only the attribute stops it.

use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

const REASON: &str = "owner_mutants_skip";
const SKIP: &str = "#[mutants::skip]\n";

const TESTS: &str = "use fx::discounted_total;

#[test]
fn below_threshold_is_unchanged() {
    assert_eq!(discounted_total(9_999), 9_999);
}

#[test]
fn above_threshold_is_discounted() {
    assert_eq!(discounted_total(10_001), 9_501);
}
";

struct Run {
    stdout: String,
    stderr: String,
    code: Option<i32>,
}

impl Run {
    fn all(&self) -> String {
        format!("{}\n{}", self.stdout, self.stderr)
    }
}

struct Repo {
    base: PathBuf,
    root: PathBuf,
}

impl Repo {
    /// A committed crate whose `change` branch moves the boundary operator of
    /// `discounted_total`, written below `attr`.
    fn new(attr: &str) -> Result<Self, String> {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!(
            "ripr-mutants-skip-acting-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        let repo = Self {
            root: base.join("fx"),
            base,
        };
        repo.write(
            "Cargo.toml",
            "[package]\nname = \"fx\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n",
        )?;
        repo.write(".gitignore", "target\nCargo.lock\n")?;
        repo.write("src/lib.rs", &lib(attr, ">="))?;
        repo.write("tests/pricing.rs", TESTS)?;
        repo.git(&["init", "-q", "-b", "main"])?;
        repo.git(&["add", "-A"])?;
        repo.git(&["commit", "-qm", "base"])?;
        repo.git(&["checkout", "-qb", "change"])?;
        repo.write("src/lib.rs", &lib(attr, ">"))?;
        repo.git(&["commit", "-qam", "change"])?;
        Ok(repo)
    }

    fn write(&self, path: &str, text: &str) -> Result<(), String> {
        let path = self.root.join(path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))
    }

    fn git(&self, args: &[&str]) -> Result<(), String> {
        let output = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(&self.root)
            .output()
            .map_err(|e| e.to_string())?;
        if output.status.success() {
            Ok(())
        } else {
            Err(format!(
                "git {args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            ))
        }
    }

    fn ripr(&self, args: &[&str]) -> Result<Run, String> {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .args(args)
            .current_dir(&self.root)
            .output()
            .map_err(|e| e.to_string())?;
        Ok(Run {
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            code: output.status.code(),
        })
    }

    fn json(&self, path: &str) -> Result<Value, String> {
        let path = self.root.join(path);
        let text = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn lib(attr: &str, operator: &str) -> String {
    format!(
        "pub const DISCOUNT_THRESHOLD: u32 = 10_000;

{attr}pub fn discounted_total(subtotal: u32) -> u32 {{
    if subtotal {operator} DISCOUNT_THRESHOLD {{
        subtotal - 500
    }} else {{
        subtotal
    }}
}}
"
    )
}

fn both() -> Result<(Repo, Repo), String> {
    Ok((Repo::new("")?, Repo::new(SKIP)?))
}

fn stdout_json(run: &Run) -> Result<Value, String> {
    serde_json::from_str(&run.stdout).map_err(|e| format!("{e}: {}", run.all()))
}

fn ensure(condition: bool, what: &str, detail: impl std::fmt::Display) -> Result<(), String> {
    if condition {
        Ok(())
    } else {
        Err(format!("{what}\n{detail}"))
    }
}

#[test]
fn gate_and_review_comments_leave_out_an_opted_out_owner() -> Result<(), String> {
    let (plain, skipped) = both()?;
    let args = ["gate", "check", "--base", "main"];
    let blocked = plain.ripr(&args)?;
    ensure(blocked.code == Some(3), "control must block", blocked.all())?;
    let passed = skipped.ripr(&args)?;
    ensure(passed.code == Some(0), "skipped must pass", passed.all())?;

    let args = [
        "review-comments",
        "--base",
        "main",
        "--head",
        "HEAD",
        "--out",
        "target/c.json",
    ];
    for (repo, attr) in [(&plain, false), (&skipped, true)] {
        let run = repo.ripr(&args)?;
        ensure(run.code == Some(0), "review-comments failed", run.all())?;
        let document = repo.json("target/c.json")?;
        let items = ["comments", "summary_only"]
            .iter()
            .filter_map(|key| document[key].as_array())
            .map(Vec::len)
            .sum::<usize>();
        ensure((items == 0) == attr, "review items", &document)?;
        let disclosure = &document["analysis_scope"]["owner_opt_outs"];
        if attr {
            ensure(disclosure["reason"] == REASON, "undisclosed", &document)?;
            ensure(
                disclosure["owners"][0] == "src/lib.rs::discounted_total",
                "owner not named",
                disclosure,
            )?;
            ensure(
                document["warnings"].to_string().contains(REASON),
                "warning must name the reason",
                &document["warnings"],
            )?;
        } else {
            ensure(disclosure.is_null(), "control discloses", disclosure)?;
        }
    }
    Ok(())
}

#[test]
fn pilot_and_repair_do_not_start_on_an_opted_out_owner() -> Result<(), String> {
    let (plain, skipped) = both()?;
    let mut seam_ids = Vec::new();
    for (repo, attr) in [(&plain, false), (&skipped, true)] {
        let run = repo.ripr(&["pilot", "--root", ".", "--base", "main"])?;
        ensure(run.code == Some(0), "pilot failed", run.all())?;
        ensure(
            run.stdout.contains("discounted_total") != attr,
            "pilot recommendation",
            run.all(),
        )?;
        ensure(
            run.stdout.contains("marked `#[mutants::skip]`") == attr,
            "pilot disclosure",
            run.all(),
        )?;
        let summary = repo.json("target/ripr/pilot/pilot-summary.json")?;
        let top = summary["top_actionable_seams"]
            .as_array()
            .ok_or("no top_actionable_seams")?;
        ensure(top.is_empty() == attr, "pilot ranking", &summary)?;
        ensure(
            summary["owner_opt_outs"].is_null() != attr,
            "pilot summary disclosure",
            &summary,
        )?;
        let exposure = repo.json("target/ripr/pilot/repo-exposure.json")?;
        ensure(
            exposure["owner_opt_outs"].is_null() != attr,
            "pilot snapshot disclosure",
            &exposure["owner_opt_outs"],
        )?;
        if attr {
            seam_ids.extend(
                exposure["owner_opt_outs"]["seam_ids"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_string),
            );
        }
    }

    let started = plain.ripr(&["repair", "--root", ".", "--base", "main"])?;
    ensure(started.code == Some(0), "control must start", started.all())?;
    let refused = skipped.ripr(&["repair", "--root", ".", "--base", "main"])?;
    ensure(refused.code != Some(0), "must not start", refused.all())?;
    ensure(
        refused.all().contains("Nothing to do for this change")
            && !refused.all().contains("write that test by hand"),
        "repair must not ask for a test",
        refused.all(),
    )?;
    ensure(!seam_ids.is_empty(), "no withheld seam id", "")?;
    for seam in &seam_ids {
        for args in [
            vec!["repair", seam.as_str(), "--root", "."],
            vec!["agent", "card", "--root", ".", "--seam-id", seam],
            vec![
                "agent",
                "packet",
                "--root",
                ".",
                "--seam-id",
                seam,
                "--json",
            ],
            vec![
                "agent",
                "repair",
                "--root",
                ".",
                "--seam-id",
                seam,
                "--phase",
                "before",
            ],
        ] {
            let run = skipped.ripr(&args)?;
            ensure(run.code == Some(3), &format!("{args:?} exit"), run.all())?;
            ensure(
                run.all().contains(REASON),
                &format!("{args:?} must name the reason"),
                run.all(),
            )?;
        }
    }
    ensure(
        !skipped.root.join("target/ripr/attempts").exists(),
        "an attempt was left behind",
        "",
    )
}

#[test]
fn listing_surfaces_leave_out_an_opted_out_owner_and_say_so() -> Result<(), String> {
    let (plain, skipped) = both()?;
    for (repo, attr) in [(&plain, false), (&skipped, true)] {
        let run = repo.ripr(&["check", "--root", ".", "--format", "repo-sarif"])?;
        let run_json = &stdout_json(&run)?["runs"][0];
        let results = run_json["results"].as_array().map_or(0, Vec::len);
        ensure((results == 0) == attr, "repo-sarif results", run_json)?;
        ensure(
            run_json["properties"]["owner_opt_outs"].is_null() != attr,
            "repo-sarif disclosure",
            &run_json["properties"],
        )?;

        let run = repo.ripr(&[
            "check",
            "--root",
            ".",
            "--format",
            "agent-seam-packets-json",
        ])?;
        let packets = stdout_json(&run)?;
        ensure(
            (packets["packets_total"] == 0) == attr,
            "agent packets",
            &packets,
        )?;
        ensure(
            packets["owner_opt_outs"].is_null() != attr,
            "agent packets disclosure",
            &packets,
        )?;

        let run = repo.ripr(&["diff", "--root", ".", "--base", "main", "--json"])?;
        let diff = stdout_json(&run)?;
        let changed = diff["changed_seams"].as_array().map_or(0, Vec::len);
        ensure((changed == 0) == attr, "diff changed_seams", &diff)?;
        ensure(
            diff["owner_opt_outs"].is_null() != attr,
            "diff disclosure",
            &diff,
        )?;

        let run = repo.ripr(&["pr-evidence", "--base", "main"])?;
        ensure(run.code == Some(0), "pr-evidence failed", run.all())?;
        let evidence = repo.json("target/ripr/pr/repo-exposure.json")?;
        let summary = &evidence["summary"];
        ensure(
            (summary["severe_gaps"] == 0) == attr,
            "pr-evidence severe gaps",
            summary,
        )?;
        ensure(
            summary["requires_targeted_mutation"] == !attr,
            "pr-evidence mutation route",
            summary,
        )?;
        ensure(
            summary["withheld_by_owner_opt_out"].is_null() != attr,
            "pr-evidence disclosure",
            summary,
        )?;

        let run = repo.ripr(&["agent", "brief", "--root", ".", "--base", "main", "--json"])?;
        let brief = stdout_json(&run)?;
        let seams = brief["top_seams"].as_array().map_or(0, Vec::len);
        ensure((seams == 0) == attr, "agent brief", &brief)?;
        ensure(
            brief["warnings"].to_string().contains(REASON) == attr,
            "agent brief warning",
            &brief["warnings"],
        )?;
    }
    Ok(())
}
