//! #21190: a baselined gap that was fixed or deleted must resolve although
//! another function in the same file holds a seam ripr cannot judge. A gap
//! whose own function ripr can no longer judge must stay in the baseline.
//!
//! Every test drives the real `ripr` binary along the pull-request route:
//! `gate check --base` -> `baseline create`, then after the change
//! `gate check --base` -> `baseline diff` and `baseline update`.

use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

/// `bytes < threshold` compares against an opaque call result, so ripr
/// withholds its seam as a static limitation.
const UNJUDGED: &str = "
pub fn short(bytes: u64, f: fn() -> u64) -> bool {
    let threshold = f();
    bytes < threshold
}
";
const UNJUDGED_TEST: &str = "#[test]\nfn shorts() {\n    assert!(fx::short(1, || 5));\n}\n";

fn major_tier(condition: &str) -> String {
    format!(
        "pub fn major_tier(major: u64) -> u8 {{\n    if {condition} {{\n        2\n    }} else {{\n        1\n    }}\n}}\n"
    )
}

/// Far from the boundary, so `major > 10` is a gap.
const WEAK_TEST: &str = "#[test]\nfn major_tiers() {\n    assert_eq!(fx::major_tier(1), 1);\n    assert_eq!(fx::major_tier(500), 2);\n}\n";
const EXACT_TEST: &str = "#[test]\nfn major_exact() {\n    assert_eq!(fx::major_tier(10), 1);\n    assert_eq!(fx::major_tier(11), 2);\n}\n";
const GAP_OWNER: &str = "src/lib.rs::major_tier";

struct Repo {
    base: PathBuf,
    root: PathBuf,
}

impl Repo {
    /// Commits a crate with both functions, then the edit that opens the gap
    /// in `major_tier`, and baselines that second commit.
    fn with_baselined_gap() -> Result<Self, String> {
        let base = std::env::temp_dir().join(format!(
            "ripr-baseline-unresolved-{}-{}",
            std::process::id(),
            NEXT_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&base);
        let root = base.join("fx");
        fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
        fs::create_dir_all(root.join("tests")).map_err(|e| e.to_string())?;
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"fx\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n",
        )
        .map_err(|e| e.to_string())?;
        let repo = Self { base, root };
        repo.run("git", &["init", "-q"])?;
        let tests = format!("{WEAK_TEST}{UNJUDGED_TEST}");
        repo.commit(&format!("{}{UNJUDGED}", major_tier("major >= 10")), &tests)?;
        repo.commit(&format!("{}{UNJUDGED}", major_tier("major > 10")), &tests)?;
        repo.gate_check("before")?;
        repo.ripr(&[
            "baseline",
            "create",
            "--from",
            &repo.path("before-gate.json"),
            "--out",
            &repo.path("baseline.json"),
        ])?;
        let baseline = repo.read("baseline.json")?;
        if entries_of(&baseline, GAP_OWNER) == 0 {
            return Err(format!(
                "fixture: no baselined gap in major_tier: {baseline}"
            ));
        }
        Ok(repo)
    }

    fn run(&self, program: &str, args: &[&str]) -> Result<(), String> {
        let output = Command::new(program)
            .args(args)
            .current_dir(&self.root)
            .env("RIPR_CACHE_DIR", self.base.join("cache"))
            .output()
            .map_err(|e| format!("run {program} {args:?}: {e}"))?;
        if output.status.success() {
            return Ok(());
        }
        Err(format!(
            "{program} {args:?} failed: {}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ))
    }

    fn ripr(&self, args: &[&str]) -> Result<(), String> {
        self.run(env!("CARGO_BIN_EXE_ripr"), args)
    }

    fn commit(&self, lib: &str, tests: &str) -> Result<(), String> {
        fs::write(self.root.join("src/lib.rs"), lib).map_err(|e| e.to_string())?;
        fs::write(self.root.join("tests/tiers.rs"), tests).map_err(|e| e.to_string())?;
        self.run("git", &["add", "-A"])?;
        self.run(
            "git",
            &[
                "-c",
                "user.name=ripr-test",
                "-c",
                "user.email=ripr-test@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "-m",
                "change",
            ],
        )
    }

    fn gate_check(&self, label: &str) -> Result<(), String> {
        self.ripr(&[
            "gate",
            "check",
            "--base",
            "HEAD~1",
            "--mode",
            "visible-only",
            "--out",
            &self.path(&format!("{label}-gate.json")),
            "--out-md",
            &self.path(&format!("{label}-gate.md")),
            "--guidance-out",
            &self.path(&format!("{label}-guidance.json")),
        ])
    }

    /// Commits the change and returns the baseline delta and the baseline
    /// that `--remove-resolved` leaves.
    fn after(&self, lib: &str, tests: &str) -> Result<(Value, Value), String> {
        self.commit(lib, tests)?;
        self.gate_check("after")?;
        let scope = self.read("after-gate.json")?["analysis_scope"].clone();
        if scope["static_limited_omitted_seams"].as_u64().is_none() {
            return Err(format!("fixture: want a withheld seam, got {scope}"));
        }
        let (baseline, gate) = (self.path("baseline.json"), self.path("after-gate.json"));
        self.ripr(&[
            "baseline",
            "diff",
            "--baseline",
            &baseline,
            "--current",
            &gate,
            "--out",
            &self.path("delta.json"),
            "--out-md",
            &self.path("delta.md"),
        ])?;
        self.ripr(&[
            "baseline",
            "update",
            "--baseline",
            &baseline,
            "--current",
            &gate,
            "--remove-resolved",
            "--out",
            &self.path("updated.json"),
        ])?;
        Ok((self.read("delta.json")?, self.read("updated.json")?))
    }

    fn path(&self, name: &str) -> String {
        self.base.join(name).to_string_lossy().into_owned()
    }

    fn read(&self, name: &str) -> Result<Value, String> {
        let text = fs::read_to_string(self.path(name)).map_err(|e| format!("read {name}: {e}"))?;
        serde_json::from_str(&text).map_err(|e| format!("{name} is not JSON: {e}"))
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn entries_of(baseline: &Value, owner: &str) -> usize {
    baseline["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| entry["changed_owner"] == owner)
        .count()
}

#[test]
fn a_fixed_gap_resolves_beside_a_seam_ripr_cannot_judge() -> Result<(), String> {
    let repo = Repo::with_baselined_gap()?;
    let lib = format!("{}{UNJUDGED}", major_tier("major > 10 /* fixed */"));
    let (delta, updated) = repo.after(&lib, &format!("{WEAK_TEST}{EXACT_TEST}{UNJUDGED_TEST}"))?;
    assert_eq!(delta["delta"]["resolved"], 1, "{delta}");
    assert_eq!(entries_of(&updated, GAP_OWNER), 0, "{updated}");
    Ok(())
}

#[test]
fn a_deleted_gap_resolves_beside_a_seam_ripr_cannot_judge() -> Result<(), String> {
    let repo = Repo::with_baselined_gap()?;
    // The unjudged function is edited too, so it stays in the reviewed scope.
    let lib = UNJUDGED.replace("bytes < threshold", "threshold > bytes");
    let (delta, updated) = repo.after(&lib, UNJUDGED_TEST)?;
    assert_eq!(delta["delta"]["resolved"], 1, "{delta}");
    assert_eq!(entries_of(&updated, GAP_OWNER), 0, "{updated}");
    Ok(())
}

/// The baselined comparison now reads an opaque call result. Nothing was
/// fixed, so the entry stays, and the reason names the function.
#[test]
fn a_gap_ripr_can_no_longer_judge_stays_in_the_baseline() -> Result<(), String> {
    let repo = Repo::with_baselined_gap()?;
    let lib = "fn limit(f: fn() -> u64) -> u64 {
    f()
}

pub fn major_tier(major: u64) -> u8 {
    let threshold = limit(|| 10);
    if major > threshold {
        2
    } else {
        1
    }
}
";
    let (delta, updated) = repo.after(
        &format!("{lib}{UNJUDGED}"),
        &format!("{WEAK_TEST}{UNJUDGED_TEST}"),
    )?;
    assert_eq!(delta["delta"]["resolved"], 0, "{delta}");
    assert_eq!(entries_of(&updated, GAP_OWNER), 1, "{updated}");
    let named = delta["items"].as_array().into_iter().flatten().any(|item| {
        item["reason"]
            .as_str()
            .is_some_and(|r| r.contains(GAP_OWNER))
    });
    assert!(named, "{delta}");
    Ok(())
}

/// The gap's code moves to a function the base does not have, or its type is
/// renamed, and now reads an opaque call result. No test was added.
#[test]
fn a_gap_whose_code_moved_out_of_sight_stays_in_the_baseline() -> Result<(), String> {
    let body = "    let threshold = limit(|| 10);\n    if major > threshold {\n        2\n    } else {\n        1\n    }\n";
    let limit = "fn limit(f: fn() -> u64) -> u64 {\n    f()\n}\n\n";
    let renamed = format!("{limit}pub fn tier_of(major: u64) -> u8 {{\n{body}}}\n");
    let extracted = format!(
        "{limit}fn pick(major: u64) -> u8 {{\n{body}}}\n\npub fn major_tier(major: u64) -> u8 {{\n    pick(major)\n}}\n"
    );
    let into_type = format!(
        "{limit}pub struct Tiers;\n\nimpl Tiers {{\n    pub fn major_tier(major: u64) -> u8 {{\n{body}    }}\n}}\n"
    );
    for (lib, call) in [
        (renamed, "fx::tier_of"),
        (extracted, "fx::major_tier"),
        (into_type, "fx::Tiers::major_tier"),
    ] {
        let repo = Repo::with_baselined_gap()?;
        let tests = format!("{WEAK_TEST}{UNJUDGED_TEST}").replace("fx::major_tier", call);
        let (delta, updated) = repo.after(&format!("{lib}{UNJUDGED}"), &tests)?;
        assert_eq!(delta["delta"]["resolved"], 0, "{call}: {delta}");
        assert_eq!(entries_of(&updated, GAP_OWNER), 1, "{call}: {updated}");
    }
    Ok(())
}

/// Writes `{label}-gate.json`, the gate decision over a whole-workspace gap
/// ledger of the current tree.
fn ledger_gate(repo: &Repo, label: &str) -> Result<String, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["check", "--format", "repo-exposure-json"])
        .current_dir(&repo.root)
        .env("RIPR_CACHE_DIR", repo.base.join("cache"))
        .output()
        .map_err(|e| format!("run ripr check: {e}"))?;
    let (exposure, ledger, gate) = (
        repo.path(&format!("{label}-exposure.json")),
        repo.path(&format!("{label}-ledger.json")),
        repo.path(&format!("{label}-gate.json")),
    );
    fs::write(&exposure, &output.stdout).map_err(|e| e.to_string())?;
    repo.ripr(&[
        "reports",
        "gap-ledger",
        "--repo-exposure",
        &exposure,
        "--out",
        &ledger,
        "--out-md",
        &repo.path("ledger.md"),
    ])?;
    repo.ripr(&[
        "gate",
        "evaluate",
        "--gap-ledger",
        &ledger,
        "--mode",
        "visible-only",
        "--out",
        &gate,
        "--out-md",
        &repo.path("ledger-gate.md"),
    ])?;
    Ok(gate)
}

/// #21191: the gate judges no record of a whole-workspace ledger, so each one
/// reads `not_applicable`. The baseline made from it was empty, and a reviewed
/// gap that was still open read as suppressed.
#[test]
fn a_whole_workspace_ledger_baselines_its_open_gaps_and_keeps_them_present() -> Result<(), String> {
    let repo = Repo::with_baselined_gap()?;
    let diff = |baseline: &str, gate: &str| {
        repo.ripr(&[
            "baseline",
            "diff",
            "--baseline",
            &repo.path(baseline),
            "--current",
            gate,
            "--out",
            &repo.path("delta.json"),
            "--out-md",
            &repo.path("delta.md"),
        ])?;
        repo.read("delta.json")
    };
    let gate = ledger_gate(&repo, "open")?;
    let reviewed = repo.read("baseline.json")?["entries"]
        .as_array()
        .map_or(0, Vec::len);
    let delta = diff("baseline.json", &gate)?;
    assert_eq!(delta["delta"]["still_present"], reviewed, "{delta}");

    repo.ripr(&[
        "baseline",
        "create",
        "--from",
        &gate,
        "--out",
        &repo.path("from-ledger.json"),
    ])?;
    let created = repo.read("from-ledger.json")?;
    let entries = created["entries"].as_array().ok_or("no entries")?;
    assert!(
        entries
            .iter()
            .any(|entry| entry["path"] == "src/lib.rs" && entry["line"] == 2),
        "the open gap on `major > 10` is in the baseline: {created}"
    );
    let delta = diff("from-ledger.json", &gate)?;
    assert_eq!(delta["delta"]["still_present"], entries.len(), "{delta}");

    let lib = format!("{}{UNJUDGED}", major_tier("major > 10 /* fixed */"));
    repo.commit(&lib, &format!("{WEAK_TEST}{EXACT_TEST}{UNJUDGED_TEST}"))?;
    let gate = ledger_gate(&repo, "fixed")?;
    let delta = diff("from-ledger.json", &gate)?;
    assert_eq!(delta["delta"]["resolved"], 1, "{delta}");
    assert_eq!(
        delta["delta"]["still_present"],
        entries.len() - 1,
        "{delta}"
    );
    Ok(())
}
