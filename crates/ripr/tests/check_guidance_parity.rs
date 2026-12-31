//! Check-versus-guidance parity for a changed fn no test calls (#13892).
//!
//! `ripr check --format missed-txt` lists every changed-line actionable gap.
//! `ripr review-comments` must carry each of those gaps to PR guidance, as a
//! card or as a `suppressed` entry with a named reason, so `ripr gate
//! evaluate --pr-guidance` evaluates it. Before #13892 an uncalled owner whose
//! boundary operand is computed (`cents % 100 > 49`) was listed by `check`
//! but reached guidance only as free warning text, and the gate never saw it.

#![cfg(feature = "lang-rust")]

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

const COMMENTS_JSON: &str = "target/ripr/review/comments.json";
const GATE_JSON: &str = "target/ripr/reports/gate-decision.json";
const GATE_MD: &str = "target/ripr/reports/gate-decision.md";

/// Base source: one tested boundary and one owner no test calls.
const BASE_SOURCE: &str = r#"pub fn discount_percent(amount: u32) -> u32 {
    if amount >= 100 { 15 } else { 0 }
}

pub fn uncalled_rounding(cents: u32) -> u32 {
    if cents % 100 > 50 { cents / 100 + 1 } else { cents / 100 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discount_boundary() {
        assert_eq!(discount_percent(100), 15);
        assert_eq!(discount_percent(99), 0);
    }
}
"#;

/// Line of the `uncalled_rounding` predicate in [`BASE_SOURCE`].
const UNCALLED_LINE: u64 = 6;

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn unique_root(label: &str) -> Result<PathBuf, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    Ok(std::env::temp_dir().join(format!(
        "ripr-guidance-parity-{label}-{stamp}-{}-{}",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    )))
}

fn commit(root: &Path, message: &str) -> Result<(), String> {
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

/// Temp git repo whose HEAD commit replaces `from` with `to` in `src/lib.rs`.
fn build_repo(label: &str, from: &str, to: &str) -> Result<Fixture, String> {
    build_repo_from_source(label, BASE_SOURCE, from, to)
}

fn build_repo_from_source(
    label: &str,
    base: &str,
    from: &str,
    to: &str,
) -> Result<Fixture, String> {
    let root = unique_root(label)?;
    std::fs::create_dir_all(root.join("src"))
        .map_err(|error| format!("create {}: {error}", root.display()))?;
    let fixture = Fixture(root);
    let root = fixture.0.as_path();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"guidance-parity\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .map_err(|error| format!("write Cargo.toml: {error}"))?;
    std::fs::write(root.join("src/lib.rs"), base)
        .map_err(|error| format!("write src/lib.rs: {error}"))?;
    fixture_git_ok(root, &["init", "-q"])?;
    fixture_git_ok(root, &["config", "core.autocrlf", "false"])?;
    fixture_git_ok(root, &["add", "Cargo.toml", "src/lib.rs"])?;
    commit(root, "base")?;
    let changed = base.replacen(from, to, 1);
    if changed == base {
        return Err(format!("fixture change {from:?} -> {to:?} altered nothing"));
    }
    std::fs::write(root.join("src/lib.rs"), changed)
        .map_err(|error| format!("write changed src/lib.rs: {error}"))?;
    fixture_git_ok(root, &["add", "src/lib.rs"])?;
    commit(root, "change")?;
    Ok(fixture)
}

fn run_ripr(root: &Path, args: &[&str]) -> Result<Output, String> {
    Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(args)
        .output()
        .map_err(|error| format!("spawn ripr {args:?} in {}: {error}", root.display()))
}

fn diagnose(label: &str, output: &Output) -> String {
    format!(
        "{label} exited {:?}\nstdout:\n{}\nstderr:\n{}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn read_json(path: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("read {}: {error}", path.display()))?;
    serde_json::from_str(&text)
        .map_err(|error| format!("parse {}: {error}\n{text}", path.display()))
}

/// `(file, line)` of every gap line `check --format missed-txt` lists.
fn missed_gaps(root: &Path) -> Result<Vec<(String, u64)>, String> {
    let output = run_ripr(
        root,
        &[
            "check",
            "--root",
            ".",
            "--base",
            "HEAD~1",
            "--format",
            "missed-txt",
        ],
    )?;
    if !output.status.success() {
        return Err(diagnose("check --format missed-txt", &output));
    }
    let text = String::from_utf8_lossy(&output.stdout).to_string();
    let mut gaps = Vec::new();
    for line in text.lines().filter(|line| !line.starts_with("# ")) {
        let mut parts = line.splitn(3, ':');
        let (Some(file), Some(number)) = (parts.next(), parts.next()) else {
            return Err(format!("unparsable missed-txt line {line:?}"));
        };
        let number = number
            .parse::<u64>()
            .map_err(|error| format!("missed-txt line number in {line:?}: {error}"))?;
        gaps.push((file.to_string(), number));
    }
    Ok(gaps)
}

fn review_comments(root: &Path) -> Result<Value, String> {
    review_comments_from(root, "HEAD~1")
}

fn review_comments_from(root: &Path, base: &str) -> Result<Value, String> {
    let output = run_ripr(
        root,
        &[
            "review-comments",
            "--root",
            ".",
            "--base",
            base,
            "--head",
            "HEAD",
            "--out",
            COMMENTS_JSON,
        ],
    )?;
    if !output.status.success() {
        return Err(diagnose("review-comments", &output));
    }
    read_json(&root.join(COMMENTS_JSON))
}

/// The Markdown explanation follows the changed files, including when the
/// checkout contains Rust that the diff never touched (#16336).
#[test]
#[cfg(feature = "lang-python")]
fn review_scope_distinguishes_python_from_reduced_rust() -> Result<(), Box<dyn std::error::Error>> {
    const PY: &str = "def discount(n):\n    if n >= 5:\n        return 10\n    return 0\n";
    const RS: &str = "pub fn discount(n: i32) -> i32 {\n    if n >= 5 { 10 } else { 0 }\n}\n";
    for (label, python_changed, rust_changed, rust_files) in [
        ("python", true, false, 0),
        ("rust", false, true, 1),
        ("reduced-rust", false, true, 161),
        ("mixed", true, true, 1),
        ("python-in-rust", true, false, 1),
        ("deleted-python", true, false, 0),
        ("nested-python", true, false, 0),
    ] {
        let fixture = Fixture(unique_root(label)?);
        let nested = fixture.0.join("python package");
        let root = if label == "nested-python" {
            &nested
        } else {
            &fixture.0
        };
        std::fs::create_dir_all(root.join("src"))?;
        std::fs::create_dir(root.join("tests"))?;
        if rust_files > 0 {
            std::fs::write(
                root.join("Cargo.toml"),
                "[package]\nname='pricing'\nversion='0.1.0'\nedition='2024'\n",
            )?;
            std::fs::write(root.join("src/lib.rs"), RS)?;
            std::fs::write(
                root.join("tests/pricing.rs"),
                "#[test]\nfn above() { assert_eq!(pricing::discount(8), 10); }\n",
            )?;
            for i in 1..rust_files {
                std::fs::write(
                    root.join(format!("src/unrelated{i}.rs")),
                    "pub fn unrelated() {}\n",
                )?;
            }
        }
        if python_changed {
            std::fs::write(
                root.join("ripr.toml"),
                "[languages]\nenabled = ['python', 'rust']\n",
            )?;
            std::fs::write(root.join("pricing.py"), PY)?;
            std::fs::write(
                root.join("tests/test_pricing.py"),
                "from pricing import discount\n\ndef test_above():\n    assert discount(8) == 10\n",
            )?;
        }
        fixture_git_ok(&fixture.0, &["init", "-q"])?;
        fixture_git_ok(root, &["add", "."])?;
        commit(root, "base")?;
        fixture_git_ok(root, &["branch", "review-base"])?;
        if label == "deleted-python" {
            std::fs::remove_file(root.join("pricing.py"))?;
        } else if python_changed {
            std::fs::write(root.join("pricing.py"), PY.replace(">=", ">"))?;
        }
        if rust_changed {
            std::fs::write(root.join("src/lib.rs"), RS.replace(">=", ">"))?;
        }
        fixture_git_ok(root, &["add", "-u"])?;
        commit(root, "change boundary")?;

        let report = review_comments_from(root, "review-base")?;
        let scope = &report["analysis_scope"];
        assert_eq!(scope["total_production_files"], rust_files, "{label}");
        assert_eq!(
            scope["production_files_considered"],
            u64::from(rust_changed),
            "{label}"
        );
        assert_eq!(scope["limitation"], "review_comments_diff_scope_only");
        let comments = report["comments"].as_array().ok_or("missing annotations")?;
        assert_eq!(comments.len(), usize::from(rust_changed), "{label}");
        assert!(
            comments
                .iter()
                .all(|card| card["placement"]["path"] == "src/lib.rs")
        );
        let markdown = std::fs::read_to_string(root.join(COMMENTS_JSON).with_extension("md"))?;
        assert_eq!(
            markdown.contains("large-repo-review-fast-path"),
            rust_changed,
            "{label}: {markdown}"
        );
        assert_eq!(
            markdown.contains("Python changes receive no line annotations"),
            python_changed,
            "{label}: {markdown}"
        );
        if python_changed {
            assert!(
                markdown.contains("from the reviewed workspace root"),
                "{label}"
            );
            let command = markdown
                .lines()
                .find_map(|line| {
                    line.strip_prefix("  - Python preview: `")?
                        .strip_suffix('`')
                })
                .ok_or("missing Python preview command")?;
            let args: Vec<_> = command.split_whitespace().collect();
            assert_eq!(
                args,
                [
                    "ripr",
                    "check",
                    "--root",
                    ".",
                    "--base",
                    "review-base",
                    "--committed"
                ]
            );
            let output = run_ripr(root, &args[1..])?;
            assert!(output.status.success(), "{}", diagnose(command, &output));
            if label == "deleted-python" {
                assert!(
                    String::from_utf8(output.stderr)?
                        .contains("diff deleted 1 file(s) (pricing.py)")
                );
            } else {
                assert!(
                    String::from_utf8(output.stdout)?.contains("pricing.py:2"),
                    "{label}"
                );
            }
        }
    }
    Ok(())
}

/// Run both fixture tests against each polarity. Only the owner-operand
/// control should fail when the return value changes.
fn verify_predicate_mutant(root: &Path, kills_inversion: bool) -> Result<(), String> {
    let source_path = root.join("src/lib.rs");
    let original = std::fs::read_to_string(&source_path).map_err(|e| e.to_string())?;
    let exe = root.join(format!("predicate-tests{}", std::env::consts::EXE_SUFFIX));
    for inverted in [false, true] {
        if inverted {
            std::fs::write(&source_path, original.replace("n >= 5", "n < 5"))
                .map_err(|e| e.to_string())?;
        }
        let build = Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
            .args(["--edition=2024", "--test"])
            .arg(&source_path)
            .arg("-o")
            .arg(&exe)
            .output()
            .map_err(|e| e.to_string())?;
        if !build.status.success() {
            return Err(diagnose("fixture rustc", &build));
        }
        let run = Command::new(&exe).output().map_err(|e| e.to_string())?;
        let expects_red = inverted && kills_inversion;
        let summary = if expects_red {
            "1 passed; 1 failed"
        } else {
            "2 passed; 0 failed"
        };
        if run.status.success() == expects_red
            || !String::from_utf8_lossy(&run.stdout).contains(summary)
        {
            return Err(diagnose("fixture tests", &run));
        }
    }
    Ok(())
}

#[test]
fn working_set_cards_only_refuse_closed_unrelated_assertions() -> Result<(), String> {
    let source = r#"pub fn admitted(n: i32) -> bool {
    n > 4
}
pub fn quoted(n: i32) -> i32 { n }
#[cfg(test)]
mod tests {
    #[test]
    fn smoke() {
        let seen = super::admitted(6);
        assert_eq!(super::quoted(9), 9);
    }
    #[test]
    fn admitted_is_correct() {
        assert_eq!(super::quoted(9), 9);
    }
}
"#;
    let assertion = "assert_eq!(super::quoted(9), 9);";
    for (label, input, expected_oracle) in [
        ("discarded", source.to_owned(), None),
        (
            "owner-operand",
            source.replacen(
                assertion,
                "assert_eq!(super::quoted(9), if seen { 9 } else { 8 });",
                1,
            ),
            Some("whole_object_equality"),
        ),
        (
            "guarded",
            source.replacen(assertion, "if seen { assert_eq!(super::quoted(9), 9); }", 1),
            None,
        ),
        (
            "unproven-purity",
            source.replace("i32 { n }", "i32 { std::hint::black_box(n) }"),
            Some("exact_value"),
        ),
    ] {
        let fixture = build_repo_from_source(label, &input, "n > 4", "n >= 5")?;
        let finding = check_finding(&fixture.0, 2)?;
        let smoke = finding["related_tests"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|row| row["name"] == "smoke" && row["relation_reason"] == "direct_owner_call")
            .ok_or_else(|| format!("missing direct smoke row for {label}: {finding}"))?;
        let (kind, strength) = expected_oracle.map_or(("unknown", "none"), |kind| (kind, "strong"));
        if smoke["oracle_kind"] != kind || smoke["oracle_strength"] != strength {
            return Err(format!("unexpected canonical {label} oracle: {smoke}"));
        }
        let review = review_comments(&fixture.0)?;
        let predicate = "e49f8011f2288c94";
        let rows = |field: &str| review[field].as_array().into_iter().flatten();
        let card = rows("comments").find(|row| row["seam_id"] == predicate);
        match expected_oracle {
            None => {
                let withheld = rows("suppressed").any(|row| {
                    row["seam_id"] == predicate
                        && row["reason"] == "static_limitation"
                        && row["class"] == "reachable_unrevealed"
                });
                if !withheld || card.is_some() {
                    return Err(format!(
                        "unrelated assertion still lends owner credit: {review}"
                    ));
                }
            }
            Some(kind) => {
                let card = card.ok_or_else(|| format!("lost {label} card: {review}"))?;
                if card["oracle_kind"] != kind
                    || card["oracle_strength"] != "strong"
                    || card["suggested_test"]["near_test"] != "smoke"
                {
                    return Err(format!("{label} changed its original oracle: {card}"));
                }
            }
        }
        if matches!(label, "discarded" | "owner-operand" | "guarded") {
            verify_predicate_mutant(&fixture.0, label == "owner-operand")?;
        }
    }
    Ok(())
}

/// Every `(file, line)` guidance carries: cards by placement or seam
/// location, suppressed entries by their own location.
fn guidance_locations(comments: &Value) -> Vec<(String, u64)> {
    let mut locations = Vec::new();
    for lane in ["comments", "summary_only"] {
        for card in comments[lane].as_array().into_iter().flatten() {
            for (file, line) in [
                (&card["placement"]["path"], &card["placement"]["line"]),
                (&card["seam"]["file"], &card["seam"]["line"]),
            ] {
                if let (Some(file), Some(line)) = (file.as_str(), line.as_u64()) {
                    locations.push((file.to_string(), line));
                }
            }
        }
    }
    for item in comments["suppressed"].as_array().into_iter().flatten() {
        if let (Some(file), Some(line)) = (item["file"].as_str(), item["line"].as_u64()) {
            locations.push((file.to_string(), line));
        }
    }
    locations
}

fn evaluate_gate(root: &Path) -> Result<(Output, Value), String> {
    let output = run_ripr(
        root,
        &[
            "gate",
            "evaluate",
            "--root",
            ".",
            "--pr-guidance",
            COMMENTS_JSON,
            "--mode",
            "acknowledgeable",
            "--out",
            GATE_JSON,
        ],
    )?;
    let gate = read_json(&root.join(GATE_JSON))
        .map_err(|error| format!("{error}\n{}", diagnose("gate evaluate", &output)))?;
    Ok((output, gate))
}

#[test]
fn every_check_listed_gap_on_an_uncalled_changed_fn_reaches_guidance() -> Result<(), String> {
    let fixture = build_repo("uncalled", "cents % 100 > 50", "cents % 100 > 49")?;
    let gaps = missed_gaps(&fixture.0)?;
    // Fixture construction: check must list the uncalled owner's predicate,
    // or the parity claim has no subject.
    let uncalled = ("src/lib.rs".to_string(), UNCALLED_LINE);
    if !gaps.contains(&uncalled) {
        return Err(format!(
            "check --format missed-txt did not list the uncalled predicate at src/lib.rs:{UNCALLED_LINE}: {gaps:?}"
        ));
    }

    let comments = review_comments(&fixture.0)?;
    let locations = guidance_locations(&comments);
    let missing: Vec<_> = gaps.iter().filter(|gap| !locations.contains(gap)).collect();
    if !missing.is_empty() {
        return Err(format!(
            "check-listed gaps absent from review guidance: {missing:?}\ncomments={comments:#}"
        ));
    }

    // The withheld seam is disclosed with a named reason, never silently.
    let withheld = comments["suppressed"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|item| item["file"] == "src/lib.rs" && item["line"] == UNCALLED_LINE)
        .ok_or_else(|| format!("uncalled predicate is not itemized in suppressed: {comments:#}"))?;
    if withheld["reason"] != "static_limitation" {
        return Err(format!("withheld seam must name its reason: {withheld}"));
    }
    let message = withheld["message"].as_str().unwrap_or_default();
    let class = withheld["class"].as_str().unwrap_or_default();
    // An owner no test calls is ungripped; `class` keeps the grip word the
    // gate reads, and the message names it in exposure words.
    if class != "ungripped"
        || !message.contains("Changed no_static_path seam")
        || message.contains("ungripped")
    {
        return Err(format!(
            "withheld seam must carry its grip class and name it in exposure words: {withheld}"
        ));
    }
    if !message.contains("activation_boundary_input_unresolved")
        || !message.contains("not evidence")
    {
        return Err(format!(
            "withheld message must name the limitation and its absence semantics: {message}"
        ));
    }
    if comments["summary"]["suppressed"].as_u64()
        != comments["suppressed"]
            .as_array()
            .map(|items| items.len() as u64)
    {
        return Err(format!(
            "summary.suppressed disagrees with suppressed[]: {comments:#}"
        ));
    }
    Ok(())
}

#[test]
fn gate_evaluates_the_withheld_uncalled_gap_with_its_named_reason() -> Result<(), String> {
    let fixture = build_repo("gate", "cents % 100 > 50", "cents % 100 > 49")?;
    let comments = review_comments(&fixture.0)?;
    let seam_id = comments["suppressed"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|item| item["file"] == "src/lib.rs" && item["line"] == UNCALLED_LINE)
        .and_then(|item| item["seam_id"].as_str())
        .ok_or_else(|| format!("no suppressed entry for the uncalled predicate: {comments:#}"))?
        .to_string();

    let (output, gate) = evaluate_gate(&fixture.0)?;
    let decision = gate["decisions"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|decision| decision["source_id"] == seam_id.as_str())
        .ok_or_else(|| {
            format!(
                "gate did not evaluate the uncalled predicate {seam_id}: {gate:#}\n{}",
                diagnose("gate evaluate", &output)
            )
        })?;
    // A static limitation is disclosed, never a blocking repair claim.
    if decision["decision"] != "suppressed" {
        return Err(format!(
            "withheld seam must evaluate as suppressed: {decision:#}"
        ));
    }
    let withheld_class = comments["suppressed"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|item| item["seam_id"] == seam_id.as_str())
        .map(|item| item["class"].clone());
    if withheld_class.is_none() || Some(decision["static_class"].clone()) != withheld_class {
        return Err(format!(
            "gate decision must carry the withheld seam's class: {decision:#}"
        ));
    }
    // The count warning must not deny the suppressed decision listed above.
    let contradicting = gate["warnings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .find(|warning| warning.contains("not gate candidates"));
    if let Some(warning) = contradicting {
        return Err(format!(
            "gate warning contradicts the suppressed decision: {warning}"
        ));
    }
    let names_suppressed = gate["warnings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .any(|warning| {
            warning.contains("static_limited_omitted_seams")
                && warning.contains("listed as suppressed decisions")
        });
    if !names_suppressed {
        return Err(format!(
            "gate must warn about the static-limited count and point at the suppressed list: {gate:#}"
        ));
    }
    let reason = decision["gate_reason"].to_string();
    if !reason.contains("static_limitation") {
        return Err(format!(
            "gate reason must name static_limitation: {decision:#}"
        ));
    }
    if output.status.code() != Some(0) {
        return Err(format!(
            "a gate with only a disclosed static limitation must pass: {gate:#}\n{}",
            diagnose("gate evaluate", &output)
        ));
    }
    let markdown = std::fs::read_to_string(fixture.0.join(GATE_MD))
        .map_err(|error| format!("read {GATE_MD}: {error}"))?;
    let anchor = format!("src/lib.rs:{UNCALLED_LINE}");
    let suppressed_section = markdown
        .split("## Suppressed")
        .nth(1)
        .map(|rest| rest.split("\n## ").next().unwrap_or(rest))
        .ok_or_else(|| format!("gate-decision.md has no Suppressed section:\n{markdown}"))?;
    let disclosed = suppressed_section
        .lines()
        .any(|line| line.contains(&anchor) && line.contains("static_limitation"));
    if !disclosed {
        return Err(format!(
            "gate-decision.md does not name the withheld seam at {anchor}:\n{markdown}"
        ));
    }
    Ok(())
}

/// The typed limit #14951 names for the uncalled owner's computed operand.
const BOUNDARY_INPUT_LIMIT: &str = "activation_boundary_input_unresolved";

fn check_output(root: &Path, format: &str) -> Result<String, String> {
    let output = run_ripr(
        root,
        &[
            "check", "--root", ".", "--base", "HEAD~1", "--format", format,
        ],
    )?;
    if !output.status.success() {
        return Err(diagnose(&format!("check --format {format}"), &output));
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

/// The `check --format json` finding on `src/lib.rs:line`.
fn check_finding(root: &Path, line: u64) -> Result<Value, String> {
    let text = check_output(root, "json")?;
    let report: Value = serde_json::from_str(&text)
        .map_err(|error| format!("parse check json: {error}\n{text}"))?;
    report["findings"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|finding| {
            finding["probe"]["line"].as_u64() == Some(line)
                && finding["probe"]["file"]
                    .as_str()
                    .is_some_and(|file| file.ends_with("src/lib.rs"))
        })
        .cloned()
        .ok_or_else(|| format!("check json has no finding at src/lib.rs:{line}: {report:#}"))
}

/// The `#ripr agent` header line of `check --format agent`.
fn agent_header(root: &Path) -> Result<String, String> {
    let text = check_output(root, "agent")?;
    text.lines()
        .find(|line| line.starts_with("#ripr agent "))
        .map(str::to_string)
        .ok_or_else(|| format!("check --format agent printed no header:\n{text}"))
}

fn static_limitation_entry(comments: &Value, line: u64) -> Option<Value> {
    comments["suppressed"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|item| {
            item["file"] == "src/lib.rs"
                && item["line"] == line
                && item["reason"] == "static_limitation"
        })
        .cloned()
}

#[test]
fn check_json_review_guidance_and_agent_header_agree_on_the_withheld_boundary_input()
-> Result<(), String> {
    // #14951: one seam, three surfaces. The typed kind is the authority: the
    // finding must carry it, guidance must still withhold the seam under it,
    // and the agent header must read it as a named limit, not a gap.
    let fixture = build_repo("agreement", "cents % 100 > 50", "cents % 100 > 49")?;
    let finding = check_finding(&fixture.0, UNCALLED_LINE)?;
    if finding["classification"] != "no_static_path" {
        return Err(format!("the class must not move: {finding:#}"));
    }
    if finding["static_limit_kind"] != BOUNDARY_INPUT_LIMIT {
        return Err(format!(
            "check json must carry the typed `{BOUNDARY_INPUT_LIMIT}` kind: {finding:#}"
        ));
    }
    // Fixture construction: this is the uncalled-owner shape the header
    // otherwise counts as a gap (#14820).
    let reach = finding["ripr"]["reach"]["summary"]
        .as_str()
        .unwrap_or_default();
    if finding["ripr"]["reach"]["state"] != "no" || !reach.ends_with("(unreferenced in workspace)")
    {
        return Err(format!(
            "fixture must be an unreferenced owner: {finding:#}"
        ));
    }

    let comments = review_comments(&fixture.0)?;
    let withheld = static_limitation_entry(&comments, UNCALLED_LINE)
        .ok_or_else(|| format!("seam must stay withheld as static_limitation: {comments:#}"))?;
    let message = withheld["message"].as_str().unwrap_or_default();
    if !message.contains(BOUNDARY_INPUT_LIMIT) {
        return Err(format!(
            "withheld entry must name the typed kind: {withheld}"
        ));
    }

    let header = agent_header(&fixture.0)?;
    if !header.contains(" gaps=0 ") {
        return Err(format!(
            "agent header must not count the limit as a gap: {header}"
        ));
    }
    let agent = check_output(&fixture.0, "agent")?;
    if agent.contains("no test calls `uncalled_rounding`") {
        return Err(format!(
            "agent output must not route the limit as a gap: {agent}"
        ));
    }
    Ok(())
}

#[test]
fn a_parameter_operand_on_the_uncalled_owner_is_a_gap_on_every_surface() -> Result<(), String> {
    // Discriminating control: the same uncalled owner comparing its parameter
    // with a literal has no unresolved boundary input, so no surface names
    // the limit and the header counts the gap.
    let fixture = build_repo("param", "cents % 100 > 50", "cents > 49")?;
    let finding = check_finding(&fixture.0, UNCALLED_LINE)?;
    if finding["classification"] != "no_static_path" || !finding["static_limit_kind"].is_null() {
        return Err(format!(
            "a parameter operand must not carry a static limit: {finding:#}"
        ));
    }
    let comments = review_comments(&fixture.0)?;
    if let Some(entry) = static_limitation_entry(&comments, UNCALLED_LINE) {
        return Err(format!(
            "a parameter operand must not be withheld as a static limitation: {entry}"
        ));
    }
    let header = agent_header(&fixture.0)?;
    if !header.contains(" gaps=1 ") {
        return Err(format!("the uncalled owner must count as a gap: {header}"));
    }
    Ok(())
}

#[test]
fn well_tested_change_lists_nothing_and_the_gate_passes() -> Result<(), String> {
    // Negative control: the changed boundary keeps both sides pinned by
    // exact assertions, so nothing is listed, withheld, or blocking.
    let fixture = build_repo("tested", "amount >= 100", "amount > 99")?;
    let gaps = missed_gaps(&fixture.0)?;
    if !gaps.is_empty() {
        return Err(format!("well-tested change listed gaps: {gaps:?}"));
    }
    let comments = review_comments(&fixture.0)?;
    let withheld: Vec<_> = comments["suppressed"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["reason"] == "static_limitation")
        .collect();
    if !withheld.is_empty() {
        return Err(format!("well-tested change withheld seams: {withheld:?}"));
    }
    let (output, gate) = evaluate_gate(&fixture.0)?;
    if output.status.code() != Some(0) || gate["status"] == "blocked" {
        return Err(format!(
            "well-tested change must not block: {gate:#}\n{}",
            diagnose("gate evaluate", &output)
        ));
    }
    Ok(())
}

#[test]
fn unrelated_assertion_matches_the_review_card_honesty_corpus() -> Result<(), String> {
    let base = "pub fn admitted(n: i32) -> bool {
    n > 4
}

pub fn quoted(n: i32) -> i32 { n }

#[cfg(test)]
mod tests {
    #[test]
    fn observes_value() {
        assert_eq!(super::quoted(9), 9);
    }
}
";
    let fixture = build_repo_from_source("unrelated-oracle", base, "n > 4", "n >= 5")?;
    let live = review_comments(&fixture.0)?;
    let expected = read_json(&Path::new(env!("CARGO_MANIFEST_DIR")).join(
        "../../fixtures/evidence-promotion-honesty-corpus/reports/rust-review-card-unrelated-oracle.json"
    ))?;
    for lane in ["comments", "summary_only"] {
        let cards = live[lane]
            .as_array()
            .ok_or("missing live review card lane")?;
        let projected = cards
            .iter()
            .map(|card| {
                serde_json::json!({
                    "seam_id": card.get("seam_id"),
                    "seam": card.get("seam"),
                    "oracle_kind": card.get("oracle_kind"),
                    "oracle_strength": card.get("oracle_strength"),
                    "suggested_test": {
                        "near_test": card.pointer("/suggested_test/near_test"),
                        "related_test": card.pointer("/suggested_test/related_test")
                    }
                })
            })
            .collect::<Vec<_>>();
        if cards.iter().any(|card| {
            card.pointer("/suggested_test/near_test").is_none()
                || card.pointer("/suggested_test/related_test").is_none()
        }) || expected.get(lane) != Some(&Value::Array(projected))
        {
            return Err(format!(
                "live {lane} differs from the retained review-card projection: {cards:?}"
            ));
        }
    }
    Ok(())
}

/// #6589: compare the actual check producer and the guidance that gate check
/// consumes. The same Rust commit is used in both single- and mixed-language ranges.
#[test]
fn gate_check_guidance_keeps_unsupported_scope_without_adding_comments() -> Result<(), String> {
    let fixture = build_repo_from_source(
        "excluded-language",
        "pub fn eligible(x: i32) -> bool { x > 1 }\n",
        "x > 1",
        "x >= 1",
    )?;
    let root = &fixture.0;
    let capture = |base: &str, expect_go: bool, expect_rust: bool| -> Result<Value, String> {
        let check = run_ripr(
            root,
            &["check", "--base", base, "--committed", "--format", "json"],
        )?;
        if !check.status.success() {
            return Err(diagnose("check", &check));
        }
        let check: Value = serde_json::from_slice(&check.stdout).map_err(|err| err.to_string())?;
        let gate = run_ripr(
            root,
            &[
                "gate",
                "check",
                "--base",
                base,
                "--head",
                "HEAD",
                "--mode",
                "acknowledgeable",
            ],
        )?;
        if !gate.status.success() {
            return Err(diagnose("gate check", &gate));
        }
        let guidance = read_json(&root.join(COMMENTS_JSON))?;
        let markdown = std::fs::read_to_string(root.join(COMMENTS_JSON).with_extension("md"))
            .map_err(|err| err.to_string())?;
        let rows = check["language_completeness"]["languages"]
            .as_array()
            .ok_or("missing check language rows")?;
        let go = rows.iter().find(|row| row["language"] == "go");
        let decision = read_json(&root.join(GATE_JSON))?;
        let gate_markdown =
            std::fs::read_to_string(root.join(GATE_MD)).map_err(|e| e.to_string())?;
        let counts = &decision["analysis_scope"]["diff_review_file_counts"];
        assert_eq!(
            counts,
            &guidance["analysis_scope"]["diff_review_file_counts"]
        );
        let count_row = |reviewed, unsupported| {
            serde_json::json!({
                "reviewed_changed_production_files": reviewed, "unsupported_changed_files": unsupported
            })
        };
        assert_eq!(
            counts.get("rust"),
            (expect_rust && expect_go).then(|| count_row(1, 0)).as_ref()
        );
        assert_eq!(
            counts.get("go"),
            expect_go.then(|| count_row(0, 2)).as_ref()
        );
        assert_eq!(gate_markdown.contains("| `go` | 0 | 2 |"), expect_go);
        let excluded = guidance["analysis_scope"].get("excluded_languages");
        if expect_go {
            let row = go.ok_or("fixture did not reach the unsupported Go producer")?;
            assert_eq!(row["status"], "unsupported");
            assert_eq!(row["findings"], 0);
            assert_eq!(
                row["limitations"],
                serde_json::json!(["2 changed file(s) in a language with no ripr adapter"])
            );
            assert_eq!(excluded, Some(&serde_json::json!([row])));
        } else {
            assert!(go.is_none());
            assert!(excluded.is_none());
        }
        assert_eq!(
            markdown.contains("excluded language: go (unsupported)"),
            expect_go
        );
        Ok(guidance)
    };

    let rust = capture("HEAD^", false, true)?;
    assert_eq!(rust["summary"]["comments"], 2);
    std::fs::write(
        root.join("check.go"),
        "package edge\nfunc eligible(x int) bool { return x >= 1 }\n",
    )
    .map_err(|err| err.to_string())?;
    std::fs::write(root.join("check_test.go"), "package edge\n").map_err(|e| e.to_string())?;
    fixture_git_ok(root, &["add", "check.go", "check_test.go"])?;
    commit(root, "add Go source")?;

    let go = capture("HEAD^", true, false)?;
    for lane in ["comments", "summary_only", "suppressed"] {
        assert_eq!(go[lane], serde_json::json!([]), "{lane}");
    }
    let mixed = capture("HEAD~2", true, true)?;
    for lane in ["summary", "comments", "summary_only", "suppressed"] {
        assert_eq!(mixed[lane], rust[lane], "{lane}");
    }

    let empty = capture("HEAD", false, false)?;
    assert_eq!(
        empty["analysis_scope"]["changed_files"],
        serde_json::json!([])
    );
    assert_eq!(empty["summary"], go["summary"]);
    Ok(())
}

/// #17623: a changed file in a language ripr does not analyze is a scope
/// disclosure, not a failure. The recovery names another check
/// (`verify_separately`) on the JSON and human surfaces instead of telling
/// the user to "inspect the failure" when nothing failed.
#[test]
fn unsupported_language_recovery_names_another_check_not_a_failure() -> Result<(), String> {
    let fixture = build_repo_from_source(
        "unsupported-language-recovery",
        "pub fn eligible(x: i32) -> bool { x > 1 }\n",
        "x > 1",
        "x >= 1",
    )?;
    let root = &fixture.0;
    std::fs::write(
        root.join("check.go"),
        "package edge\nfunc eligible(x int) bool { return x >= 1 }\n",
    )
    .map_err(|err| err.to_string())?;
    fixture_git_ok(root, &["add", "check.go"])?;
    commit(root, "add Go source")?;

    let json = check_output(root, "json")?;
    let report: Value =
        serde_json::from_str(&json).map_err(|error| format!("parse check json: {error}"))?;
    let limitations = report["analysis_outcome"]["outcome"]["limitations"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let go = limitations
        .iter()
        .find(|limitation| {
            limitation["bounded_detail"]
                .as_str()
                .is_some_and(|detail| detail.contains("check.go"))
        })
        .ok_or_else(|| format!("no limitation names check.go: {limitations:#?}"))?;
    assert_eq!(go["kind"], "language_scope_unsupported", "{go:#}");
    assert_eq!(go["recovery"]["kind"], "verify_separately", "{go:#}");

    let human = check_output(root, "human")?;
    let line = human
        .lines()
        .find(|line| line.contains("Limitation:") && line.contains("check.go"))
        .ok_or_else(|| format!("human output has no limitation line for check.go:\n{human}"))?;
    assert!(!line.contains("recovery:"), "{line}");
    assert!(
        human.contains("  What to do: Not analyzed (Go: 1)"),
        "{human}"
    );
    assert!(!human.contains("inspect the failure"), "{human}");
    Ok(())
}

/// #17623: a changed Rust file no Cargo target compiles is out of reach
/// until the source changes; nothing failed. The recovery names the edit
/// (`edit_source`) rather than "inspect the failure".
#[test]
fn uncompiled_module_recovery_names_the_edit_not_a_failure() -> Result<(), String> {
    let fixture = build_repo_from_source(
        "uncompiled-module-recovery",
        "pub fn eligible(x: i32) -> bool { x > 1 }\n",
        "x > 1",
        "x >= 1",
    )?;
    let root = &fixture.0;
    std::fs::write(
        root.join("src/orphan.rs"),
        "pub fn orphan(x: i32) -> bool { x >= 1 }\n",
    )
    .map_err(|err| err.to_string())?;
    fixture_git_ok(root, &["add", "src/orphan.rs"])?;
    commit(root, "add a module no target declares")?;

    let json = check_output(root, "json")?;
    let report: Value =
        serde_json::from_str(&json).map_err(|error| format!("parse check json: {error}"))?;
    let limitations = report["analysis_outcome"]["outcome"]["limitations"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let orphan = limitations
        .iter()
        .find(|limitation| limitation["path"].as_str() == Some("src/orphan.rs"))
        .ok_or_else(|| format!("no limitation names src/orphan.rs: {limitations:#?}"))?;
    assert_eq!(orphan["kind"], "language_scope_unsupported", "{orphan:#}");
    assert_eq!(orphan["recovery"]["kind"], "edit_source", "{orphan:#}");

    let human = check_output(root, "human")?;
    let line = human
        .lines()
        .find(|line| line.contains("Limitation:") && line.contains("src/orphan.rs"))
        .ok_or_else(|| {
            format!("human output has no limitation line for src/orphan.rs:\n{human}")
        })?;
    assert!(!line.contains("recovery:"), "{line}");
    let step = orphan["recovery"]["detail"]
        .as_str()
        .ok_or("no recovery detail")?;
    assert!(
        human.contains(&format!("  What to do: {}.\n", step.trim_end_matches('.'))),
        "{human}"
    );
    assert!(!human.contains("inspect the failure"), "{human}");
    Ok(())
}

/// One owner whose only test stays far from the changed boundary.
const WEAK_TEST_SOURCE: &str = r#"pub fn surcharge(amount: u64) -> u64 {
    if amount > 100 { amount + 7 } else { amount }
}

#[cfg(test)]
mod surcharge_tests {
    #[test]
    fn surcharge_extremes() {
        assert_eq!(super::surcharge(500), 507);
        assert_eq!(super::surcharge(5), 5);
    }
}
"#;

/// #21681: a review its cap cut short blocks `calibrated-gate`. Beside a gap
/// ledger the gate judged the same findings from the review, but dropped the
/// review's own limits, and passed.
#[test]
fn a_capped_review_beside_a_gap_ledger_keeps_its_limits() -> Result<(), String> {
    let fixture = build_repo_from_source(
        "ledger-capped",
        WEAK_TEST_SOURCE,
        "amount > 100",
        "amount >= 100",
    )?;
    let root = &fixture.0;
    review_comments(root)?;
    let mut capped = read_json(&root.join(COMMENTS_JSON))?;
    let limits = [
        ("cap_omitted_seams", Value::from(4)),
        (
            "cap_omitted_seams_may_include_changed_lines",
            Value::from(true),
        ),
        ("static_limited_omitted_seams", Value::from(2)),
        ("budget_stopped_seams", Value::from(3)),
    ];
    for (key, value) in &limits {
        capped["analysis_scope"][*key] = value.clone();
    }
    let finding = capped["comments"]
        .as_array()
        .into_iter()
        .chain(capped["summary_only"].as_array())
        .flatten()
        .next()
        .ok_or("fixture: the review must list a finding")?
        .clone();
    const LEDGER: &str = "target/ripr/ledger.json";
    const BASELINE: &str = "target/ripr/empty-baseline.json";
    for (path, text) in [
        (COMMENTS_JSON, capped.to_string()),
        (
            BASELINE,
            r#"{"schema_version":"0.1","tool":"ripr","kind":"gate_baseline","reviewed":true,"entries":[]}"#
                .to_string(),
        ),
    ] {
        std::fs::write(root.join(path), text).map_err(|e| e.to_string())?;
    }
    // Suppressed by the ledger, so the ledger decides the only finding.
    let decided = serde_json::json!({"gap_records": [{
        "gap_id": "gap:decided",
        "seam_id": finding["seam_id"],
        "canonical_gap_id": finding["canonical_gap_id"],
        "policy_state": "suppressed"
    }]});
    for (ledger, limits_apply) in [
        (None, true),
        (Some(serde_json::json!({"gap_records": []})), true),
        (Some(decided), false),
    ] {
        let mut args = vec![
            "gate",
            "evaluate",
            "--root",
            ".",
            "--pr-guidance",
            COMMENTS_JSON,
            "--baseline",
            BASELINE,
            "--mode",
            "calibrated-gate",
            "--out",
            GATE_JSON,
        ];
        if let Some(ledger) = &ledger {
            std::fs::write(root.join(LEDGER), ledger.to_string()).map_err(|e| e.to_string())?;
            args.extend(["--gap-ledger", LEDGER]);
        }
        let output = run_ripr(root, &args)?;
        let gate = read_json(&root.join(GATE_JSON))
            .map_err(|error| format!("{error}\n{}", diagnose("gate", &output)))?;
        let warnings = gate["warnings"].to_string();
        for (key, value) in &limits {
            if (gate["analysis_scope"][*key] == *value) != limits_apply {
                return Err(format!("{key} with {ledger:?}: {gate:#}"));
            }
        }
        for warned in [
            "cap_omitted_seams: 4 seam(s)",
            "static_limited_omitted_seams: 2 seam(s)",
            "budget_stopped_seams: 3 scoped seam(s)",
        ] {
            if warnings.contains(warned) != limits_apply {
                return Err(format!("`{warned}` with {ledger:?}: {gate:#}"));
            }
        }
        let expected = if limits_apply { Some(3) } else { Some(0) };
        if output.status.code() != expected {
            return Err(format!(
                "exit with {ledger:?}: {}",
                diagnose("gate", &output)
            ));
        }
    }
    Ok(())
}

/// #21215: with `--gap-ledger` the gate takes its candidates from the ledger,
/// and a guidance finding the ledger has no record for used to get no
/// decision: `pass`, exit 0, no warning. Such a finding is now judged from
/// the guidance, so in every mode the run with an empty ledger exits and
/// decides as the run on the guidance alone does, and it warns. The first
/// mode is the control: the guidance alone blocks there.
#[test]
fn guidance_findings_missing_from_the_gap_ledger_never_read_pass() -> Result<(), String> {
    let fixture = build_repo_from_source(
        "ledger-unjudged",
        WEAK_TEST_SOURCE,
        "amount > 100",
        "amount >= 100",
    )?;
    let root = &fixture.0;
    review_comments(root)?;

    const LEDGER: &str = "target/ripr/empty-ledger.json";
    std::fs::write(root.join(LEDGER), r#"{"gap_records":[]}"#).map_err(|e| e.to_string())?;
    const BASELINE: &str = "target/ripr/empty-baseline.json";
    std::fs::write(
        root.join(BASELINE),
        r#"{"schema_version":"0.1","tool":"ripr","kind":"gate_baseline","reviewed":true,"entries":[]}"#,
    )
    .map_err(|e| e.to_string())?;
    let gate = |mode: &str, ledger: bool| -> Result<(Option<i32>, Value), String> {
        let mut args = vec![
            "gate",
            "evaluate",
            "--root",
            ".",
            "--pr-guidance",
            COMMENTS_JSON,
            "--baseline",
            BASELINE,
            "--mode",
            mode,
            "--out",
            GATE_JSON,
        ];
        if ledger {
            args.extend(["--gap-ledger", LEDGER]);
        }
        let output = run_ripr(root, &args)?;
        let gate = read_json(&root.join(GATE_JSON))
            .map_err(|error| format!("{error}\n{}", diagnose(mode, &output)))?;
        Ok((output.status.code(), gate))
    };
    let unrecorded_warning = |gate: &Value| {
        gate["warnings"].as_array().is_some_and(|warnings| {
            warnings.iter().any(|warning| {
                warning
                    .as_str()
                    .is_some_and(|text| text.contains("the gap ledger has no record for"))
            })
        })
    };
    let decisions_from_guidance = |gate: &Value| {
        gate["decisions"].as_array().map(|decisions| {
            decisions
                .iter()
                .filter(|decision| decision["source"] != "gap_decision_ledger")
                .count()
        })
    };
    for mode in ["acknowledgeable", "baseline-check", "calibrated-gate"] {
        let (alone_exit, alone) = gate(mode, false)?;
        if mode == "acknowledgeable" && (alone_exit != Some(3) || alone["status"] != "blocked") {
            return Err(format!("control: the guidance alone must block: {alone:#}"));
        }
        let (exit, with_ledger) = gate(mode, true)?;
        let warned = with_ledger["warnings"].as_array().is_some_and(|warnings| {
            warnings.iter().any(|warning| {
                warning.as_str().is_some_and(|text| {
                    text.contains("pr_guidance holds 1 finding(s) (first: src/lib.rs:2)")
                        && text.contains("without `--gap-ledger`")
                })
            })
        });
        if exit != alone_exit
            || with_ledger["status"] == "pass"
            || with_ledger["summary"]["evaluated"] != alone["summary"]["evaluated"]
            || with_ledger["summary"]["blocking"] != alone["summary"]["blocking"]
            || with_ledger["new_unsuppressed"]["count"] != alone["new_unsuppressed"]["count"]
            || !warned
        {
            return Err(format!(
                "{mode}: with an empty ledger the gate must warn and decide as the guidance \
                 alone does (exit {alone_exit:?}); got exit {exit:?}: {with_ledger:#}\nalone: {alone:#}"
            ));
        }
        if decisions_from_guidance(&with_ledger) != Some(1) {
            return Err(format!(
                "{mode}: the unrecorded finding must be the one guidance decision: {with_ledger:#}"
            ));
        }
    }

    // #21652: a ledger built from the same change by the real producers holds
    // a record for the finding, but a repo-exposure record declines to be a
    // gate candidate (`repo_scoped_not_pr_local`). That record used to be the
    // only candidate: `not_applicable`, `pass`, exit 0. The finding is judged
    // from the guidance instead, and the declined record is not a second
    // decision for it.
    for args in [
        &["pilot", "--root", ".", "--base", "HEAD~1", "--quiet"][..],
        &[
            "reports",
            "gap-ledger",
            "--repo-exposure",
            "target/ripr/pilot/repo-exposure.json",
            "--root",
            ".",
            "--out",
            LEDGER,
        ][..],
    ] {
        let output = run_ripr(root, args)?;
        if !output.status.success() {
            return Err(diagnose("build the recorded ledger", &output));
        }
    }
    let produced = read_json(&root.join(LEDGER))?;
    if produced["records"].as_array().map(Vec::len) != Some(1)
        || produced["records"][0]["projection_eligibility"]["gate_candidate"]["reason"]
            != "repo_scoped_not_pr_local"
    {
        return Err(format!(
            "fixture: the produced ledger must hold one record that declines the gate: {produced:#}"
        ));
    }
    for mode in ["acknowledgeable", "baseline-check", "calibrated-gate"] {
        let (alone_exit, alone) = gate(mode, false)?;
        let (exit, declined) = gate(mode, true)?;
        let warned = declined["warnings"].as_array().is_some_and(|warnings| {
            warnings.iter().any(|warning| {
                warning.as_str().is_some_and(|text| {
                    text.contains(
                        "pr_guidance holds 1 finding(s) (first: src/lib.rs:2) whose gap ledger \
                         record the gate does not judge: the record is not gate-candidate \
                         eligible (`repo_scoped_not_pr_local`)",
                    )
                })
            })
        });
        if exit != alone_exit
            || declined["status"] != alone["status"]
            || declined["summary"] != alone["summary"]
            || declined["new_unsuppressed"]["count"] != alone["new_unsuppressed"]["count"]
            || decisions_from_guidance(&declined) != Some(1)
            || declined["decisions"].as_array().map(Vec::len) != Some(1)
            || !warned
            || unrecorded_warning(&declined)
        {
            return Err(format!(
                "{mode}: beside a ledger record the gate does not judge, the gate must warn and \
                 decide as the guidance alone does (exit {alone_exit:?}); got exit {exit:?}: \
                 {declined:#}\nalone: {alone:#}"
            ));
        }
    }

    // Control: a record the gate does judge (PR-local, gate-candidate
    // eligible, complete route) stays the only candidate for its finding. No
    // guidance decision is added beside it and no warning is raised.
    let mut judged = produced;
    let record = &mut judged["records"][0];
    record["scope"] = Value::from("pr_local");
    record["projection_eligibility"]["gate_candidate"] =
        serde_json::json!({"eligible": true, "reason": "pr_local_policy_target"});
    record["safe_gate_predicate"] = serde_json::json!({"policy_target_enabled": true});
    record["repair_route"]["missing_discriminator"] = Value::from("amount == 100");
    record["repair_route"]["inspection_command"] =
        Value::from("ripr explain --root . src/lib.rs:2");
    std::fs::write(root.join(LEDGER), judged.to_string()).map_err(|e| e.to_string())?;
    let (exit, recorded) = gate("acknowledgeable", true)?;
    if exit != Some(3)
        || recorded["decisions"].as_array().map(Vec::len) != Some(1)
        || recorded["decisions"][0]["source"] != "gap_decision_ledger"
        || recorded["decisions"][0]["decision"] != "blocking"
        || recorded["warnings"]
            .as_array()
            .is_some_and(|w| !w.is_empty())
    {
        return Err(format!(
            "a ledger record the gate judges must supply the one decision, with no warning \
             (exit {exit:?}): {recorded:#}"
        ));
    }

    // A record the ledger suppresses is the ledger's decision too: it stays
    // visible as `suppressed` and does not block (RIPR-SPEC-0014), and the
    // guidance finding is not judged beside it.
    judged["records"][0]["policy_state"] = Value::from("suppressed");
    std::fs::write(root.join(LEDGER), judged.to_string()).map_err(|e| e.to_string())?;
    let (exit, suppressed) = gate("acknowledgeable", true)?;
    if exit != Some(0)
        || suppressed["decisions"].as_array().map(Vec::len) != Some(1)
        || suppressed["decisions"][0]["source"] != "gap_decision_ledger"
        || suppressed["decisions"][0]["decision"] != "suppressed"
        || unrecorded_warning(&suppressed)
    {
        return Err(format!(
            "a record the ledger suppresses must stay the one, visible, non-blocking decision \
             (exit {exit:?}): {suppressed:#}"
        ));
    }

    // A guidance item that names the record by gap id alone: the unjudged
    // record is still dropped, so the finding has one decision, not two.
    let mut by_gap_id = read_json(&root.join(COMMENTS_JSON))?;
    let mut renamed = 0;
    for list in ["comments", "summary_only"] {
        for item in by_gap_id[list].as_array_mut().into_iter().flatten() {
            if let Some(item) = item.as_object_mut() {
                item.remove("seam_id");
                item.remove("canonical_gap_id");
                item.insert("gap_id".to_string(), judged["records"][0]["gap_id"].clone());
                renamed += 1;
            }
        }
    }
    judged["records"][0]["policy_state"] = Value::from("new");
    judged["records"][0]["scope"] = Value::from("repo_scoped");
    std::fs::write(root.join(LEDGER), judged.to_string()).map_err(|e| e.to_string())?;
    std::fs::write(root.join(COMMENTS_JSON), by_gap_id.to_string()).map_err(|e| e.to_string())?;
    let (_, one) = gate("acknowledgeable", true)?;
    if renamed != 1
        || one["decisions"].as_array().map(Vec::len) != Some(1)
        || decisions_from_guidance(&one) != Some(1)
        || one["status"] == "pass"
    {
        return Err(format!(
            "a finding matched by gap id alone must get one decision, from the guidance \
             ({renamed} item(s) renamed): {one:#}"
        ));
    }

    // A reviewed baseline taken from the plain guidance holds the gap.
    const REVIEWED: &str = "target/ripr/reviewed-baseline.json";
    review_comments(root)?;
    gate("acknowledgeable", false)?;
    let created = run_ripr(
        root,
        &["baseline", "create", "--from", GATE_JSON, "--out", REVIEWED],
    )?;
    if !created.status.success()
        || read_json(&root.join(REVIEWED))?["entries"]
            .as_array()
            .map(Vec::len)
            != Some(1)
    {
        return Err(diagnose(
            "fixture: baseline create with one entry",
            &created,
        ));
    }
    // Guidance built from the ledger itself restates the record the ledger
    // declines as a suppressed row carrying only its gap id. That row cannot
    // block and has no seam or canonical identity, so it must not replace
    // the record: the ledger's decision keeps the identities a baseline diff
    // matches on, and nothing is reported as judged from the guidance. The
    // status is the ledger's own here (`pass`): the row alone cannot block.
    let rebuilt = run_ripr(
        root,
        &[
            "reports",
            "gap-ledger",
            "--repo-exposure",
            "target/ripr/pilot/repo-exposure.json",
            "--root",
            ".",
            "--out",
            LEDGER,
        ],
    )?;
    if !rebuilt.status.success() {
        return Err(diagnose("rebuild the recorded ledger", &rebuilt));
    }
    let restated = run_ripr(
        root,
        &[
            "review-comments",
            "--root",
            ".",
            "--base",
            "HEAD~1",
            "--head",
            "HEAD",
            "--gap-ledger",
            LEDGER,
            "--out",
            COMMENTS_JSON,
        ],
    )?;
    if !restated.status.success() {
        return Err(diagnose("review-comments from the ledger", &restated));
    }
    let restated = read_json(&root.join(COMMENTS_JSON))?;
    let row = &restated["suppressed"][0];
    if restated["comments"].as_array().map(Vec::len) != Some(0)
        || restated["suppressed"].as_array().map(Vec::len) != Some(1)
        || row["reason"] != "not_pr_comment_eligible"
        || !row["gap_id"].is_string()
        || row.get("seam_id").is_some()
    {
        return Err(format!(
            "fixture: ledger-built guidance must restate the declined record as one \
             suppressed row with only a gap id: {restated:#}"
        ));
    }
    for mode in ["acknowledgeable", "baseline-check", "calibrated-gate"] {
        let (exit, kept) = gate(mode, true)?;
        let decision = &kept["decisions"][0];
        if exit != Some(0)
            || kept["decisions"].as_array().map(Vec::len) != Some(1)
            || decision["source"] != "gap_decision_ledger"
            || decision["decision"] != "not_applicable"
            || !decision["canonical_gap_id"].is_string()
            || !decision["seam_id"].is_string()
            || decision["id"] == "ripr-gate-unknown"
            || decisions_from_guidance(&kept) != Some(0)
            || kept["warnings"].as_array().is_some_and(|w| !w.is_empty())
        {
            return Err(format!(
                "{mode}: a suppressed row restating a ledger record must leave the record as \
                 the one identified decision (exit {exit:?}): {kept:#}"
            ));
        }
    }
    // The gap is still there, so a baseline diff of that gate report must
    // not call the reviewed entry resolved, stale or suppressed (#21191).
    const DELTA: &str = "target/ripr/reports/restated-delta.json";
    for args in [
        &[
            "gate",
            "evaluate",
            "--root",
            ".",
            "--pr-guidance",
            COMMENTS_JSON,
            "--gap-ledger",
            LEDGER,
            "--baseline",
            REVIEWED,
            "--mode",
            "visible-only",
            "--out",
            GATE_JSON,
        ][..],
        &[
            "baseline",
            "diff",
            "--root",
            ".",
            "--baseline",
            REVIEWED,
            "--current",
            GATE_JSON,
            "--out",
            DELTA,
        ][..],
    ] {
        let output = run_ripr(root, args)?;
        if !output.status.success() {
            return Err(diagnose("baseline diff of the restated run", &output));
        }
    }
    let delta = read_json(&root.join(DELTA))?;
    if delta["delta"]["resolved"] != 0
        || delta["delta"]["stale_baseline_entry"] != 0
        || delta["delta"]["suppressed"] != 0
        || delta["delta"]["still_present"] != 1
    {
        return Err(format!(
            "a gap the ledger still records must read as still present, not as resolved baseline debt: {delta:#}"
        ));
    }
    Ok(())
}

/// Run the ordinary gate → baseline delta → RIPR Zero route against an
/// empty reviewed baseline and return the Zero report.
fn ripr_zero_after_gate(root: &Path, base: &str, ledger: Option<&str>) -> Result<Value, String> {
    const BASELINE: &str = "target/ripr/zero-fixture/baseline.json";
    const DECISION: &str = "target/ripr/zero-fixture/decision.json";
    const GUIDANCE: &str = "target/ripr/zero-fixture/guidance.json";
    const DELTA: &str = "target/ripr/zero-fixture/delta.json";
    const ZERO: &str = "target/ripr/zero-fixture/zero.json";
    std::fs::create_dir_all(root.join("target/ripr/zero-fixture")).map_err(|e| e.to_string())?;
    std::fs::write(
        root.join(BASELINE),
        r#"{"schema_version":"0.1","tool":"ripr","kind":"gate_baseline","reviewed":true,"entries":[]}"#,
    )
    .map_err(|e| e.to_string())?;
    let mut steps = vec![
        (
            "gate check",
            vec![
                "gate",
                "check",
                "--base",
                base,
                "--head",
                "HEAD",
                "--mode",
                "acknowledgeable",
                "--guidance-out",
                GUIDANCE,
                "--out",
                DECISION,
            ],
        ),
        (
            "baseline diff",
            vec![
                "baseline",
                "diff",
                "--baseline",
                BASELINE,
                "--current",
                DECISION,
                "--out",
                DELTA,
            ],
        ),
        (
            "zero status",
            vec![
                "zero",
                "status",
                "--baseline",
                BASELINE,
                "--delta",
                DELTA,
                "--gate",
                DECISION,
                "--pr-guidance",
                GUIDANCE,
                "--out",
                ZERO,
            ],
        ),
    ];
    if let Some(ledger) = ledger {
        // Evaluate the same diff guidance alongside a separately supplied ledger.
        steps.insert(
            1,
            (
                "gate evaluate with a ledger",
                vec![
                    "gate",
                    "evaluate",
                    "--pr-guidance",
                    GUIDANCE,
                    "--gap-ledger",
                    ledger,
                    "--mode",
                    "acknowledgeable",
                    "--out",
                    DECISION,
                ],
            ),
        );
    }
    for (label, args) in steps {
        let output = run_ripr(root, &args)?;
        if !output.status.success() {
            return Err(diagnose(label, &output));
        }
    }
    read_json(&root.join(ZERO))
}

#[test]
fn ripr_zero_never_certifies_changed_source_excluded_from_analysis() -> Result<(), String> {
    let fixture = build_repo_from_source(
        "zero-excluded-language",
        "pub fn eligible(x: i32) -> bool { x > 1 }\n",
        "x > 1",
        "x >= 1",
    )?;
    let root = &fixture.0;
    let excluded_warning = |zero: &Value| {
        zero["warnings"].as_array().is_some_and(|warnings| {
            warnings.iter().any(|warning| {
                warning
                    .as_str()
                    .is_some_and(|text| text.contains("excluded from analysis (go)"))
            })
        })
    };

    // Rust only: visible debt, complete scope.
    let rust = ripr_zero_after_gate(root, "HEAD^", None)?;
    assert_eq!(rust["ripr_zero"]["state"], "not_yet", "{rust:#}");
    assert_eq!(rust["status"], "advisory", "{rust:#}");
    assert!(!excluded_warning(&rust), "{rust:#}");

    std::fs::write(
        root.join("check.go"),
        "package edge\nfunc eligible(x int) bool { return x >= 1 }\n",
    )
    .map_err(|err| err.to_string())?;
    fixture_git_ok(root, &["add", "check.go"])?;
    commit(root, "add Go source")?;

    // Go only: nothing analyzed, so zero findings is not a zero claim.
    let go = ripr_zero_after_gate(root, "HEAD^", None)?;
    assert_eq!(go["ripr_zero"]["state"], "unknown", "{go:#}");
    assert_eq!(go["ripr_zero"]["visible_unresolved"], 0, "{go:#}");
    assert_eq!(go["status"], "incomplete", "{go:#}");
    assert!(excluded_warning(&go), "{go:#}");

    // With both inputs the ledger owns candidate counts. Diff guidance still
    // owns changed-source exclusions, even when the ledger contains no gaps.
    let empty_ledger = "target/ripr/zero-fixture/ledger.json";
    std::fs::write(root.join(empty_ledger), r#"{"gap_records":[]}"#).map_err(|e| e.to_string())?;
    let combined = ripr_zero_after_gate(root, "HEAD^", Some(empty_ledger))?;
    assert_eq!(combined["ripr_zero"]["state"], "unknown", "{combined:#}");
    assert_eq!(combined["status"], "incomplete", "{combined:#}");
    assert!(excluded_warning(&combined), "{combined:#}");

    // Rust + Go: the Rust debt signal survives; the Go exclusion is disclosed.
    let mixed = ripr_zero_after_gate(root, "HEAD~2", None)?;
    assert_eq!(mixed["ripr_zero"]["state"], "not_yet", "{mixed:#}");
    assert_eq!(
        mixed["ripr_zero"]["visible_unresolved"], rust["ripr_zero"]["visible_unresolved"],
        "{mixed:#}"
    );
    assert_eq!(mixed["status"], "incomplete", "{mixed:#}");
    assert!(excluded_warning(&mixed), "{mixed:#}");

    // No changed source: the clean control still certifies.
    let empty = ripr_zero_after_gate(root, "HEAD", None)?;
    assert_eq!(empty["ripr_zero"]["state"], "achieved", "{empty:#}");
    assert_eq!(empty["status"], "advisory", "{empty:#}");
    assert!(!excluded_warning(&empty), "{empty:#}");
    let empty_combined = ripr_zero_after_gate(root, "HEAD", Some(empty_ledger))?;
    assert_eq!(
        empty_combined["ripr_zero"]["state"], "achieved",
        "{empty_combined:#}"
    );
    Ok(())
}

/// #20315: one boundary pinned on both sides, so the base is well tested.
const RATIO_SOURCE: &str = r#"pub fn ratio(a: &str, b: &str) -> f64 {
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    0.5
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_pair() {
        assert_eq!(ratio("", ""), 1.0);
    }

    #[test]
    fn filled_pair() {
        assert_eq!(ratio("a", "b"), 0.5);
    }
}
"#;

const CHECK_JSON: &str = "target/ripr/pr/check.json";
const CLEAN_HEADLINE: &str = "No changed-behavior spot with weak test evidence";
const CLEAN_COMMENT: &str = "RIPR found no weak-evidence spots";

/// The generated workflow's route: diff check, then guidance built over it.
fn review_comments_with_check(root: &Path) -> Result<(Value, Value), String> {
    let check = check_output(root, "json")?;
    std::fs::create_dir_all(root.join("target/ripr/pr")).map_err(|e| e.to_string())?;
    std::fs::write(root.join(CHECK_JSON), &check).map_err(|e| e.to_string())?;
    let args = [
        "review-comments",
        "--root",
        ".",
        "--base",
        "HEAD~1",
        "--head",
        "HEAD",
        "--check-output",
        CHECK_JSON,
        "--out",
        COMMENTS_JSON,
    ];
    let output = run_ripr(root, &args)?;
    if !output.status.success() {
        return Err(diagnose("review-comments --check-output", &output));
    }
    let check = serde_json::from_str(&check).map_err(|e| format!("parse check json: {e}"))?;
    Ok((check, read_json(&root.join(COMMENTS_JSON))?))
}

fn job_summary(root: &Path) -> Result<String, String> {
    let output = run_ripr(root, &["reports", "ci-summary", "--root", "."])?;
    if !output.status.success() {
        return Err(diagnose("reports ci-summary", &output));
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

/// The PR comment body that patches an earlier RIPR summary comment.
fn patched_comment(root: &Path) -> Result<String, String> {
    let pages = r#"[[{"id":55,"body":"<!-- ripr:summary -->\nearlier","user":{"login":"github-actions[bot]","type":"Bot"}}]]"#;
    std::fs::write(root.join("target/ripr/pages.json"), pages).map_err(|e| e.to_string())?;
    let guidance = read_json(&root.join(COMMENTS_JSON))?;
    let head = guidance["run_receipt"]["head_sha"]
        .as_str()
        .ok_or_else(|| format!("guidance records no head sha: {guidance:#}"))?
        .to_string();
    let args = [
        "pr-comments",
        "summary",
        "--root",
        ".",
        "--raw",
        "target/ripr/pages.json",
        "--pull-request",
        "7",
        "--head-sha",
        &head,
    ];
    let output = run_ripr(root, &args)?;
    if !output.status.success() {
        return Err(diagnose("pr-comments summary", &output));
    }
    let request = read_json(&root.join("target/ripr/review/summary/summary-request.json"))?;
    request["body"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("summary request has no body: {request}"))
}

fn changed_limitation_rows(comments: &Value) -> Vec<Value> {
    comments["suppressed"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| row["reason"] == "static_limitation" && row["on_changed_line"] == true)
        .cloned()
        .collect()
}

/// Every PR surface names `count` changed-line findings to review by hand,
/// none reads clean, and the gate lists them without blocking.
fn assert_surfaces_disclose(root: &Path, count: usize, class: &str) -> Result<(), String> {
    let wanted = format!("Changed-line findings requiring manual review: {count}");
    let summary = job_summary(root)?;
    if !summary.contains(&wanted) || summary.contains(CLEAN_HEADLINE) {
        return Err(format!("job summary must disclose {count}:\n{summary}"));
    }
    let comment = patched_comment(root)?;
    if !comment.contains(&wanted) || comment.contains(CLEAN_COMMENT) {
        return Err(format!("PR comment must disclose {count}:\n{comment}"));
    }
    let (output, gate) = evaluate_gate(root)?;
    let listed = gate["decisions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| row["decision"] == "suppressed" && row["static_class"] == class)
        .count();
    if listed != count || gate["status"] != "advisory" || output.status.code() != Some(0) {
        return Err(format!(
            "gate must list {count} {class} finding(s) as suppressed and pass as advisory: {gate:#}\n{}",
            diagnose("gate evaluate", &output)
        ));
    }
    Ok(())
}

#[test]
fn a_changed_line_unknown_seam_is_disclosed_on_every_pr_surface() -> Result<(), String> {
    // The new owner is only called with a computed value, so its boundary
    // seam is `activation_unknown`, a class guidance never offers to repair.
    let added = r#"pub fn label(score: f64) -> &'static str {
    if score >= 0.9 { "near" } else { "far" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_a_computed_score() {
        let score = ratio("", "") * 1.0;
        assert_eq!(label(score), "near");
    }
"#;
    let fixture = build_repo_from_source(
        "unknown-seam",
        RATIO_SOURCE,
        "#[cfg(test)]\nmod tests {\n    use super::*;\n",
        added,
    )?;
    let (_, comments) = review_comments_with_check(&fixture.0)?;
    let rows = changed_limitation_rows(&comments);
    if !rows.iter().any(|row| {
        row["class"] == "activation_unknown" && row["seam_id"].is_string() && row["line"] == 9
    }) {
        return Err(format!(
            "the changed activation_unknown seam must be itemized: {comments:#}"
        ));
    }
    let summary = job_summary(&fixture.0)?;
    if summary.contains(CLEAN_HEADLINE) || patched_comment(&fixture.0)?.contains(CLEAN_COMMENT) {
        return Err(format!("no surface may read clean:\n{summary}"));
    }
    // A limitation row is not a suppression, and not a clean first action.
    let output = run_ripr(
        &fixture.0,
        &[
            "first-action",
            "--root",
            ".",
            "--pr-guidance",
            COMMENTS_JSON,
        ],
    )?;
    if !output.status.success() {
        return Err(diagnose("first-action", &output));
    }
    let action = read_json(
        &fixture
            .0
            .join("target/ripr/reports/first-useful-action.json"),
    )?;
    let text = action.to_string();
    if action["status"] != "no_actionable_seam"
        || !text.contains("requiring manual review")
        || text.contains("suppressed or configured off")
        || text.contains("explicit clean state")
    {
        return Err(format!(
            "first action must ask for manual review: {action:#}"
        ));
    }
    Ok(())
}

#[test]
fn a_check_finding_the_seam_route_does_not_project_is_disclosed() -> Result<(), String> {
    // The seam route reads the `&&` to `||` predicate as pinned; `check`
    // reports the same line as infection_unknown.
    let fixture = build_repo_from_source("check-only", RATIO_SOURCE, "&&", "||")?;
    let (check, comments) = review_comments_with_check(&fixture.0)?;
    let findings = check["findings"].as_array().ok_or("missing findings")?;
    if findings.len() != 1 || findings[0]["classification"] != "infection_unknown" {
        return Err(format!(
            "fixture must have one non-exposed finding: {check:#}"
        ));
    }
    let rows = changed_limitation_rows(&comments);
    if rows.len() != 1
        || rows[0]["id"] != findings[0]["id"]
        || rows[0]["line"] != 2
        || comments["comments"] != serde_json::json!([])
    {
        return Err(format!(
            "the check finding must be disclosed without becoming guidance: {comments:#}"
        ));
    }
    assert_surfaces_disclose(&fixture.0, 1, "infection_unknown")?;
    let (_, gate) = evaluate_gate(&fixture.0)?;
    if !gate["warnings"].to_string().contains("no review guidance") {
        return Err(format!("gate must warn about the finding: {gate:#}"));
    }
    Ok(())
}

#[test]
fn exposed_and_docs_only_changes_still_read_clean() -> Result<(), String> {
    // `uncalled_rounding` is unchanged, so its limitation is not a finding of
    // either change.
    let exposed = build_repo("clean-exposed", "amount >= 100", "amount > 99")?;
    let docs = build_repo("clean-docs", "amount >= 100", "amount > 99")?;
    std::fs::write(docs.0.join("README.md"), "Words.\n").map_err(|e| e.to_string())?;
    fixture_git_ok(&docs.0, &["add", "README.md"])?;
    commit(&docs.0, "docs")?;
    for fixture in [&exposed, &docs] {
        let (check, comments) = review_comments_with_check(&fixture.0)?;
        let open = check["findings"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|finding| finding["classification"] != "exposed")
            .count();
        if open != 0 || !changed_limitation_rows(&comments).is_empty() {
            return Err(format!(
                "clean change listed a limitation: {check:#}\n{comments:#}"
            ));
        }
        let summary = job_summary(&fixture.0)?;
        if !summary.contains(CLEAN_HEADLINE) {
            return Err(format!("clean change must read clean:\n{summary}"));
        }
    }
    Ok(())
}

/// #20315: `check` names the changed line inside a multi-line condition; the
/// seam starts on the line above and its card suggests the test.
#[test]
fn a_change_inside_a_multi_line_condition_is_one_card_not_a_missing_entry() -> Result<(), String> {
    let source = r#"pub fn over(total: u32, limit: u32) -> u32 {
    let mut fee = 0;
    fee += 1;
    let _ = fee;
    if total
        > limit
    {
        return 1;
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn above() {
        assert_eq!(over(9, 3), 1);
        assert_eq!(over(1, 3), 0);
    }
}
"#;
    let fixture = build_repo_from_source("multi-line", source, "> limit\n    {", ">= limit {")?;
    let (check, comments) = review_comments_with_check(&fixture.0)?;
    let finding = &check["findings"][0];
    if finding["probe"]["line"] != 6 || finding["classification"] == "exposed" {
        return Err(format!(
            "fixture needs an open finding on line 6: {check:#}"
        ));
    }
    let card = &comments["comments"][0];
    if card["seam"]["line"] != 5 || card["placement"]["line"] != 6 {
        return Err(format!(
            "fixture needs a card displaced to line 6: {card:#}"
        ));
    }
    if comments["suppressed"] != serde_json::json!([]) {
        return Err(format!("the card speaks for the finding: {comments:#}"));
    }
    let summary = job_summary(&fixture.0)?;
    if !summary.contains("**1 changed-behavior spot where") || summary.contains(CLEAN_HEADLINE) {
        return Err(format!("the card is a changed-line spot:\n{summary}"));
    }
    let (_, gate) = evaluate_gate(&fixture.0)?;
    if gate["warnings"].to_string().contains("no review guidance") {
        return Err(format!("no finding lacks guidance: {gate:#}"));
    }
    Ok(())
}
