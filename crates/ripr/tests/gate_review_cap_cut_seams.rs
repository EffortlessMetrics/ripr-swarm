//! The review lists at most ten seams; the gate judges every changed seam
//! anyway (#21204). Each case is a real `ripr gate check` over 30 functions
//! whose tests stay far from the boundary, so that the seam the gate must
//! block on ranks past the cap.

mod common;

use common::fixture_git::fixture_git_ok;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

const GATE_JSON: &str = "target/ripr/reports/gate-decision.json";
const GUIDANCE: &str = "target/ripr/review/comments.json";

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn name(index: usize) -> String {
    format!("fee{index:02}")
}

/// Thirty functions, each with its own test module. `boundary` names the ones
/// whose predicate becomes inclusive; `touched` the ones whose test is edited.
fn source(boundary: &[usize], touched: &[usize]) -> String {
    (1..=30)
        .map(|index| {
            let name = name(index);
            let op = if boundary.contains(&index) { ">=" } else { ">" };
            let note = if touched.contains(&index) {
                " // touched"
            } else {
                ""
            };
            format!(
                "\npub fn {name}(amount: u64) -> u64 {{\n    if amount {op} 100 {{ amount + 7 }} else {{ amount }}\n}}\n\n#[cfg(test)]\nmod {name}_tests {{\n    #[test]\n    fn {name}_extremes() {{{note}\n        assert_eq!(super::{name}(500), 507);\n        assert_eq!(super::{name}(5), 5);\n    }}\n}}\n"
            )
        })
        .collect()
}

/// The line of `fee30`'s predicate.
fn fee30_line(source: &str) -> Result<u64, String> {
    let mut inside = false;
    for (index, line) in source.lines().enumerate() {
        inside |= line.starts_with("pub fn fee30(");
        if inside && line.contains("if amount") {
            return u64::try_from(index + 1).map_err(|error| error.to_string());
        }
    }
    Err("fixture has no fee30 predicate".to_string())
}

fn write(root: &Path, relative: &str, text: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    std::fs::write(&path, text).map_err(|error| format!("write {}: {error}", path.display()))
}

fn commit_all(root: &Path, message: &str) -> Result<(), String> {
    fixture_git_ok(root, &["add", "-A"])?;
    fixture_git_ok(
        root,
        &[
            "-c",
            "user.name=RIPR test",
            "-c",
            "user.email=ripr@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            message,
        ],
    )
}

fn base_repo(label: &str) -> Result<Fixture, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "ripr-gate-cap-{label}-{stamp}-{}-{}",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    )));
    let root = fixture.0.join("repo");
    write(
        &root,
        "Cargo.toml",
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[lib]\npath = \"src/lib.rs\"\n",
    )?;
    write(&root, "src/lib.rs", &source(&[], &[]))?;
    write(&root, ".gitignore", "target/\n")?;
    fixture_git_ok(&root, &["init", "-q"])?;
    fixture_git_ok(&root, &["symbolic-ref", "HEAD", "refs/heads/main"])?;
    fixture_git_ok(&root, &["config", "core.autocrlf", "false"])?;
    commit_all(&root, "base")?;
    fixture_git_ok(&root, &["checkout", "-q", "-b", "pr"])?;
    Ok(fixture)
}

fn ripr(fixture: &Fixture, args: &[&str]) -> Result<Output, String> {
    Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(fixture.0.join("repo"))
        .env("RIPR_CACHE_DIR", fixture.0.join("cache"))
        .args(args)
        .output()
        .map_err(|error| format!("spawn ripr {args:?}: {error}"))
}

fn expect_exit(output: &Output, code: i32) -> Result<(), String> {
    if output.status.code() == Some(code) {
        return Ok(());
    }
    Err(format!(
        "expected exit {code}, got {:?}\nstdout:\n{}\nstderr:\n{}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    ))
}

fn read_json(fixture: &Fixture, relative: &str) -> Result<Value, String> {
    let path = fixture.0.join("repo").join(relative);
    let text = std::fs::read_to_string(&path)
        .map_err(|error| format!("read {}: {error}", path.display()))?;
    serde_json::from_str(&text).map_err(|error| format!("parse {}: {error}", path.display()))
}

fn array<'a>(value: &'a Value, key: &str) -> Result<&'a Vec<Value>, String> {
    value[key]
        .as_array()
        .ok_or_else(|| format!("no {key} array"))
}

fn blocking(decision: &Value) -> Result<Vec<&Value>, String> {
    Ok(array(decision, "decisions")?
        .iter()
        .filter(|item| item["decision"] == "blocking")
        .collect())
}

fn cap_warnings(decision: &Value) -> Result<usize, String> {
    Ok(array(decision, "warnings")?
        .iter()
        .filter(|warning| {
            warning
                .as_str()
                .is_some_and(|text| text.contains("cap_omitted_seams"))
        })
        .count())
}

/// `fee01..=fee13` change with their tests (advisory); `fee30` changes alone.
fn commit_case_a(fixture: &Fixture) -> Result<String, String> {
    let touched = (1..=13).collect::<Vec<_>>();
    let mut boundary = touched.clone();
    boundary.push(30);
    let text = source(&boundary, &touched);
    let root = fixture.0.join("repo");
    write(&root, "src/lib.rs", &text)?;
    commit_all(&root, "change")?;
    Ok(text)
}

fn assert_only_fee30_blocks(decision: &Value, text: &str, judged: usize) -> Result<(), String> {
    assert_eq!(decision["status"], "blocked", "{decision}");
    assert_eq!(array(decision, "decisions")?.len(), judged, "{decision}");
    let blocking = blocking(decision)?;
    assert_eq!(blocking.len(), 1, "{decision}");
    let line = fee30_line(text)?;
    assert!(
        blocking.iter().all(
            |item| item["placement"]["line"] == line && item["source"] == "pr_guidance_summary"
        ),
        "expected the fee30 seam on line {line}: {blocking:?}"
    );
    assert_eq!(cap_warnings(decision)?, 0, "{decision}");
    Ok(())
}

#[test]
fn default_mode_blocks_on_a_gap_the_cap_cuts() -> Result<(), String> {
    let fixture = base_repo("a")?;
    let text = commit_case_a(&fixture)?;
    expect_exit(&ripr(&fixture, &["gate", "check", "--base", "main"])?, 3)?;

    let guidance = read_json(&fixture, GUIDANCE)?;
    let scope = &guidance["analysis_scope"];
    assert_eq!(scope["cap_omitted_seams"], 4, "{scope}");
    assert_eq!(scope["cap_omitted_seams_itemized"], 4, "{scope}");
    assert_eq!(scope["cap_omitted_seams_not_itemized"], 0, "{scope}");
    // The review summary must not present a seam the gate judges as silenced.
    let summary = std::fs::read_to_string(fixture.0.join("repo/target/ripr/review/comments.md"))
        .map_err(|error| format!("read comments.md: {error}"))?;
    let judged_lines = summary
        .lines()
        .filter(|line| {
            line.contains("summary_cap (not suppressed: past the review list limit at `src/lib.rs:")
                && line.contains("still judges it")
        })
        .count();
    assert_eq!(judged_lines, 4, "{summary}");
    assert_only_fee30_blocks(&read_json(&fixture, GATE_JSON)?, &text, 14)
}

#[test]
fn baseline_check_blocks_only_the_new_gap_past_the_cap() -> Result<(), String> {
    let fixture = base_repo("b")?;
    let root = fixture.0.join("repo");
    let baselined = (1..=20).collect::<Vec<_>>();
    write(&root, "src/lib.rs", &source(&baselined, &[]))?;
    commit_all(&root, "twenty")?;
    expect_exit(
        &ripr(
            &fixture,
            &["gate", "check", "--base", "main", "--mode", "visible-only"],
        )?,
        0,
    )?;
    expect_exit(
        &ripr(
            &fixture,
            &[
                "baseline",
                "create",
                "--from",
                GATE_JSON,
                "--out",
                "target/base.json",
            ],
        )?,
        0,
    )?;
    let baseline = read_json(&fixture, "target/base.json")?;
    assert_eq!(array(&baseline, "entries")?.len(), 20, "{baseline}");

    let mut boundary = baselined;
    boundary.push(30);
    let text = source(&boundary, &[]);
    write(&root, "src/lib.rs", &text)?;
    commit_all(&root, "one more")?;
    expect_exit(
        &ripr(
            &fixture,
            &[
                "gate",
                "check",
                "--base",
                "main",
                "--mode",
                "baseline-check",
                "--baseline",
                "target/base.json",
            ],
        )?,
        3,
    )?;
    assert_only_fee30_blocks(&read_json(&fixture, GATE_JSON)?, &text, 21)
}

#[test]
fn guidance_without_cut_cards_still_warns() -> Result<(), String> {
    let fixture = base_repo("old")?;
    commit_case_a(&fixture)?;
    expect_exit(&ripr(&fixture, &["gate", "check", "--base", "main"])?, 3)?;
    let produced = read_json(&fixture, GUIDANCE)?;
    // calibrated-gate needs a baseline; every gap of this change is in it.
    expect_exit(
        &ripr(
            &fixture,
            &[
                "baseline",
                "create",
                "--from",
                GATE_JSON,
                "--out",
                "target/base.json",
            ],
        )?,
        0,
    )?;
    let evaluate = |guidance: &Value, mode: &str, code: i32| -> Result<Value, String> {
        write(
            &fixture.0.join("repo"),
            "target/guidance.json",
            &guidance.to_string(),
        )?;
        expect_exit(
            &ripr(
                &fixture,
                &[
                    "gate",
                    "evaluate",
                    "--pr-guidance",
                    "target/guidance.json",
                    "--mode",
                    mode,
                    "--baseline",
                    "target/base.json",
                ],
            )?,
            code,
        )?;
        read_json(&fixture, GATE_JSON)
    };
    // Control: the produced document neither warns nor blocks on the cap.
    let decision = evaluate(&produced, "calibrated-gate", 0)?;
    assert_eq!(cap_warnings(&decision)?, 0, "{decision}");

    // The cards replaced by the bare rows an older producer or a gap ledger
    // writes, with and without the itemized claim.
    for keep_claim in [false, true] {
        let mut guidance = produced.clone();
        for item in guidance["suppressed"]
            .as_array_mut()
            .ok_or("no suppressed array")?
        {
            *item = serde_json::json!({
                "seam_id": item["seam_id"],
                "file": item["seam"]["file"],
                "line": item["seam"]["line"],
                "reason": item["reason"],
                "message": item["message"],
            });
        }
        if !keep_claim {
            let scope = guidance["analysis_scope"]
                .as_object_mut()
                .ok_or("no analysis_scope")?;
            scope.remove("cap_omitted_seams_itemized");
            scope.remove("cap_omitted_seams_not_itemized");
        }
        for (mode, code) in [("acknowledgeable", 0), ("calibrated-gate", 3)] {
            let decision = evaluate(&guidance, mode, code)?;
            assert!(cap_warnings(&decision)? >= 1, "{decision}");
            assert!(blocking(&decision)?.is_empty(), "{decision}");
        }
    }
    Ok(())
}
