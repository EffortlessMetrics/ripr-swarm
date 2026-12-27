//! Agent-facing output byte budgets (token-footprint regression guard).
//!
//! One five-gap diff is analyzed through the surfaces an agent actually reads.
//! Each ceiling sits a little above the measured size, so redundancy added to
//! any of these outputs fails here instead of silently taxing every agent turn.
//! A deliberate cut lowers the ceiling in the same change; a deliberate
//! addition must justify raising it.
use super::{DeclaredHunkScratch, printed_path, run_command, unique_external_workspace};
use std::fs;
use std::path::Path;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

const BASE: &str = "pub fn can_vote(age: u32) -> bool { age > 18 }\n\
pub fn clamp(v: i32, lo: i32, hi: i32) -> i32 { if v < lo { lo } else if v > hi { hi } else { v } }\n\
pub fn discount(total: u32) -> u32 { if total > 100 { total - 10 } else { total } }\n\
pub fn parse(text: &str) -> Result<u32, String> { if text.len() > 5 { return Err(\"long\".into()); } text.parse::<u32>().map_err(|e| e.to_string()) }\n\
pub fn tier(n: u32) -> &'static str { if n >= 10 { \"gold\" } else { \"basic\" } }\n";

/// Same-file tests, unchanged by the diff: one loose test per function.
const TESTS: &str = "#[cfg(test)]\nmod tests {\n    use super::*;\n\
    #[test] fn vote() { assert!(can_vote(30)); }\n\
    #[test] fn clamp_ok() { assert_eq!(clamp(5, 0, 10), 5); }\n\
    #[test] fn disc() { assert!(discount(200) < 200); }\n\
    #[test] fn parses() { assert!(parse(\"12\").is_ok()); }\n\
    #[test] fn gold() { assert_eq!(tier(50), \"gold\"); }\n}\n";

/// Also the subject of `check_work_budget`, so both budgets measure one diff.
pub(super) fn workspace(label: &str) -> TestResult<(std::path::PathBuf, DeclaredHunkScratch)> {
    let project = unique_external_workspace(label)?;
    let cleanup = DeclaredHunkScratch(project.clone());
    fs::create_dir_all(project.join("src"))?;
    fs::write(
        project.join("Cargo.toml"),
        "[package]\nname = \"fx\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    let changed = BASE
        .replace("age > 18", "age >= 18")
        .replace("v > hi", "v >= hi")
        .replace("total > 100", "total >= 100")
        .replace("len() > 5", "len() >= 5")
        .replace("n >= 10", "n > 10");
    fs::write(project.join("src/lib.rs"), format!("{changed}{TESTS}"))?;
    let mut diff = String::from("--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,5 +1,5 @@\n");
    for (old, new) in BASE.lines().zip(changed.lines()) {
        if old == new {
            diff.push_str(&format!(" {old}\n"));
        } else {
            diff.push_str(&format!("-{old}\n+{new}\n"));
        }
    }
    fs::write(project.join("change.diff"), diff)?;
    Ok((project, cleanup))
}

fn run(project: &Path, args: &[&str]) -> TestResult<String> {
    let output = run_command(env!("CARGO_BIN_EXE_ripr"), Some(project), args)?;
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    // Measure with the absolute root replaced by a fixed token, so the
    // budget does not depend on how long the checkout path is.
    // `printed_path` is the spelling the binary prints (verbatim prefix folded,
    // `/` separators on Windows), so the measurement is host-path independent.
    let root = printed_path(project);
    Ok(String::from_utf8(output.stdout)?.replace(&root, "<root>"))
}

fn within(label: &str, text: &str, ceiling: usize) {
    eprintln!(
        "agent-output-budget {label}: {} bytes (ceiling {ceiling})",
        text.len()
    );
    assert!(
        text.len() <= ceiling,
        "{label} grew to {} bytes, over its {ceiling}-byte agent budget:\n{text}",
        text.len()
    );
}

#[test]
fn agent_facing_outputs_stay_inside_their_byte_budgets() -> TestResult {
    let (project, _cleanup) = workspace("agent-output-budget")?;
    // First run prints the one-time legend; budget the steady-state rerun.
    run(&project, &["check", "--diff", "change.diff"])?;
    let human = run(&project, &["check", "--diff", "change.diff"])?;
    let json = run(
        &project,
        &["check", "--diff", "change.diff", "--format", "json"],
    )?;
    let terse = run(
        &project,
        &["check", "--diff", "change.diff", "--format", "json-terse"],
    )?;
    let github = run(
        &project,
        &["check", "--diff", "change.diff", "--format", "github"],
    )?;
    // Shape behind the human budget (#13673): hidden rows that can start a
    // test carry only their id; one shared command template follows them.
    let hidden = human
        .split(
            "
Hidden:
",
        )
        .nth(1)
        .ok_or_else(|| {
            format!(
                "fixture must hide lower-priority findings:
{human}"
            )
        })?;
    let ids = hidden
        .lines()
        .filter(|line| line.trim_start().starts_with("Test id: "))
        .count();
    assert!(
        ids >= 1,
        "fixture must list a hidden row with a test id:
{human}"
    );
    assert_eq!(
        hidden.matches("--seam-id").count(),
        hidden.matches("--seam-id TEST_ID").count(),
        "hidden rows must not repeat a full stub command:
{human}"
    );
    assert_eq!(
        hidden
            .lines()
            .filter(|line| line.trim_start().starts_with("ripr agent stub"))
            .count(),
        1,
        "one shared stub command template:
{human}"
    );
    // #20248 raised this from 3_900: hidden rows print their reason whole, so
    // the hedge at the end of a long one is no longer cut (4_136 measured).
    within("check (default human)", &human, 4_200);
    within("check --format json", &json, 88_000);
    within("check --format json-terse", &terse, 38_500);
    within("check --format github", &github, 3_300);
    Ok(())
}

/// #13673: the brief states the before/after snapshot and verify commands once
/// under `next`; per-seam `verification` carries only the suggested test.
#[test]
fn agent_brief_states_workflow_commands_once() -> TestResult {
    let (project, _cleanup) = workspace("agent-brief-budget")?;
    let brief = run(
        &project,
        &["agent", "brief", "--diff", "change.diff", "--json"],
    )?;
    for command in ["before_snapshot_command", "after_snapshot_command"] {
        assert_eq!(
            brief.matches(command).count(),
            1,
            "{command} must appear once, not per seam:\n{brief}"
        );
    }
    assert!(!brief.contains("\"verify_command\""), "{brief}");
    within("agent brief --json", &brief, 8_900);
    Ok(())
}

/// #15361: through the real `ripr agent brief --json`, a brief that names a
/// seam states `value_basis` once, as one string. The note calls the values
/// changed code only while the brief names each seam as reached by a changed
/// line: the ranged form of a diff that changes five predicates does; the
/// file form, which names seams through their changed tests, and the seam
/// form, which asks for one seam by its ID, do not, and their note calls the
/// values the current source's behavior. A brief that names no seam leaves
/// the property out. The published schema 0.2 does not declare the property
/// (its root accepts extra properties), so these assertions hold the
/// producer to the extension that `docs/OUTPUT_SCHEMA.md` documents, until a
/// schema version declares it.
#[test]
fn agent_brief_json_states_the_value_basis_as_one_string_or_leaves_it_out() -> TestResult {
    // The wording that tells the two notes apart, as `docs/OUTPUT_SCHEMA.md`
    // states them.
    const CHANGED_CODE: &str = "changed code: assert what the change is meant to do (if the code does otherwise, report it)";
    const CURRENT_SOURCE: &str = "current source behavior";
    let (project, _cleanup) = workspace("agent-value-basis")?;
    let ranged = ["agent", "brief", "--diff", "change.diff", "--json"];
    let brief: serde_json::Value = serde_json::from_str(&run(&project, &ranged)?)?;
    let seam_id = brief["top_seams"][0]["seam_id"]
        .as_str()
        .ok_or("the ranged brief names no seam with an id")?
        .to_owned();
    let forms = [
        ("ranged", ranged.to_vec(), true),
        (
            "file",
            vec!["agent", "brief", "--files", "src/lib.rs", "--json"],
            false,
        ),
        (
            "seam",
            vec!["agent", "brief", "--seam-id", seam_id.as_str(), "--json"],
            false,
        ),
    ];
    for (label, args, on_changed_lines) in forms {
        let brief = run(&project, &args)?;
        let value: serde_json::Value = serde_json::from_str(&brief)?;
        let seams = value["top_seams"]
            .as_array()
            .filter(|seams| !seams.is_empty())
            .ok_or_else(|| format!("{label}: the brief names no seam:\n{brief}"))?;
        let basis = value["value_basis"]
            .as_str()
            .ok_or_else(|| format!("{label}: value_basis is not one string:\n{brief}"))?;
        // The note follows the seams' own reasons.
        let reached = seams
            .iter()
            .all(|seam| seam["why_now"]["reason"] == "changed_line_intersects_seam");
        assert_eq!(
            reached, on_changed_lines,
            "{label}: the seams a changed line reaches:\n{brief}"
        );
        assert_eq!(
            basis.contains(CHANGED_CODE),
            on_changed_lines,
            "{label}: value_basis against its seams' reasons: {basis}"
        );
        assert_eq!(
            basis.contains(CURRENT_SOURCE),
            !on_changed_lines,
            "{label}: value_basis against its seams' reasons: {basis}"
        );
        // Both notes say what to assert and what the candidates are.
        for phrase in [
            "assert what",
            "`candidate_values`: inputs or values to assert",
            "not all of one kind",
        ] {
            assert!(
                basis.contains(phrase),
                "{label}: value_basis lacks {phrase:?}: {basis}"
            );
        }
        assert_eq!(
            brief.matches("\"value_basis\"").count(),
            1,
            "{label}: the note is stated once, at the top level:\n{brief}"
        );
        if label == "seam" {
            // The seam form names the seam asked for and no other.
            assert_eq!(
                seams.len(),
                1,
                "the seam form names one seam, the one asked for:\n{brief}"
            );
            assert_eq!(
                seams[0]["seam_id"].as_str(),
                Some(seam_id.as_str()),
                "the seam form names the seam asked for:\n{brief}"
            );
        }
    }
    // A comment-only change reaches no seam. The file holds the comment too,
    // as a developer's would: given only the patch, the brief would read the
    // file's unshifted lines against the patch's shifted ones. The brief then
    // names no seam and leaves the property out, or names seams no changed
    // line reaches, and then calls their values the current source's
    // behavior, not changed code (#15361 review).
    let lib = fs::read_to_string(project.join("src/lib.rs"))?;
    fs::write(
        project.join("comment.diff"),
        "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,1 +1,2 @@\n+// a comment, and nothing else\n pub fn can_vote(age: u32) -> bool { age >= 18 }\n",
    )?;
    fs::write(
        project.join("src/lib.rs"),
        format!("// a comment, and nothing else\n{lib}"),
    )?;
    let text = run(
        &project,
        &["agent", "brief", "--diff", "comment.diff", "--json"],
    )?;
    let value: serde_json::Value = serde_json::from_str(&text)?;
    let seams = value["top_seams"]
        .as_array()
        .ok_or("top_seams is not an array")?;
    let reached = seams
        .iter()
        .any(|seam| seam["why_now"]["reason"] == "changed_line_intersects_seam");
    assert!(
        !reached,
        "a comment-only change reaches no seam by a changed line:\n{text}"
    );
    if seams.is_empty() {
        assert!(value.get("value_basis").is_none(), "{text}");
    } else {
        let basis = value["value_basis"]
            .as_str()
            .ok_or("value_basis is not one string")?;
        assert!(
            basis.contains(CURRENT_SOURCE) && !basis.contains(CHANGED_CODE),
            "a value no changed line reaches is not changed code: {basis}"
        );
    }
    // A brief that names no seam leaves the property out.
    let none = run(
        &project,
        &["agent", "brief", "--seam-id", "no-such-seam", "--json"],
    )?;
    let value: serde_json::Value = serde_json::from_str(&none)?;
    assert!(
        value["top_seams"]
            .as_array()
            .is_some_and(|seams| seams.is_empty()),
        "an unknown seam id names no seam:\n{none}"
    );
    assert!(value.get("value_basis").is_none(), "{none}");
    Ok(())
}

/// #13803: the human `agent repair --phase before` start prints the next
/// command once (stdout), keeps the fields an agent acts on (target, edit
/// boundary with its terminality, redirect stop condition), and stays inside
/// a line ceiling. Stderr repeats none of stdout's result lines.
#[test]
fn agent_repair_start_prints_one_next_command_inside_a_line_budget() -> TestResult {
    let root = super::repair_route_workspace("agent repair start budget")?;
    let _cleanup = DeclaredHunkScratch(root.clone());
    let root_arg = root.to_string_lossy().into_owned();
    let output = super::run_ripr_with_env(
        &[
            "agent",
            "repair",
            "--root",
            &root_arg,
            "--seam-id",
            super::REPAIR_ROUTE_SEAM,
            "--phase",
            "before",
        ],
        &[("RIPR_PROGRESS", "1"), ("RIPR_QUIET", "0")],
    );
    let stdout = String::from_utf8(output.stdout)?;
    let stderr = String::from_utf8(output.stderr)?;
    assert!(output.status.success(), "{stdout}\n{stderr}");
    let next = stdout
        .lines()
        .find_map(|line| line.strip_prefix("Next, after the test edit: "))
        .ok_or_else(|| format!("stdout must carry the next command:\n{stdout}"))?;
    assert!(
        next.starts_with("ripr continue ") && next.contains("--attempt repair-attempt-"),
        "{next}"
    );
    let combined = format!("{stdout}{stderr}");
    assert_eq!(
        combined.matches(next).count(),
        1,
        "the next command must print exactly once across stdout and stderr:\n{combined}"
    );
    for field in [
        "Repair prepared for seam ",
        "to tests/pricing.rs; leave production code and existing tests unchanged",
        "fails the repair attempt terminally",
        "assertion shape: ",
    ] {
        assert!(stdout.contains(field), "stdout lost `{field}`:\n{stdout}");
    }
    assert!(
        stderr.contains("write this command's output outside the repo"),
        "the redirect stop condition must stay:\n{stderr}"
    );
    for repeated in [
        "repair started. Next:",
        "is waiting for your test",
        "attempt manifest: ",
        "attempt next command",
    ] {
        assert!(
            !stderr.contains(repeated),
            "stderr must not repeat `{repeated}` from stdout:\n{stderr}"
        );
    }
    // The run line names the exact native command for the new test (#14320).
    assert!(
        stdout.contains("Run the new test: cargo test --manifest-path ")
            && stdout.contains(" --test pricing "),
        "stdout must name the focused test command:\n{stdout}"
    );
    // 16: one line more than before #14320, spent on that run command, the
    // step a developer otherwise has to work out by hand.
    let lines = combined.lines().count();
    eprintln!("agent-output-budget agent repair start: {lines} lines (ceiling 16)");
    assert!(
        lines <= 16,
        "agent repair start grew to {lines} lines, over its 16-line budget:\n{combined}"
    );
    Ok(())
}

/// The task-first `ripr repair <id>` stdout is the start summary followed by
/// the handoff card. The card must not repeat what the summary just printed
/// (changed behavior, assertion shape, continue command, packet route,
/// attempt id), and the whole stdout stays inside a byte budget.
#[test]
fn ripr_repair_start_does_not_repeat_the_summary_in_the_card() -> TestResult {
    let root = super::repair_route_workspace("ripr repair start budget")?;
    let _cleanup = DeclaredHunkScratch(root.clone());
    let root_arg = root.to_string_lossy().into_owned();
    let output = super::run_ripr_with_env(
        &["repair", super::REPAIR_ROUTE_SEAM, "--root", &root_arg],
        &[("RIPR_PROGRESS", "1"), ("RIPR_QUIET", "0")],
    );
    // The binary prints `/` separators on Windows, so fold the root the same way
    // it is printed instead of replacing the backslash spelling of the argument.
    let stdout = String::from_utf8(output.stdout)?.replace(&printed_path(&root), "<root>");
    let stderr = String::from_utf8(output.stderr)?;
    assert!(output.status.success(), "{stdout}\n{stderr}");
    // Positive: the summary and the card's own lines are both present.
    for kept in [
        "Repair prepared for seam ",
        "assertion shape: ",
        "Next, after the test edit: ripr continue ",
        "Repair brief for this gap",
        "  Ready to repair. The repair has started and is waiting for your test.",
        "  Files you may change: ",
        "  Done when: the new test passes and `ripr check` reports no test gap for it.",
    ] {
        assert!(stdout.contains(kept), "stdout lost `{kept}`:\n{stdout}");
    }
    // Negative: the card does not restate the summary.
    for repeated in [
        "  Changed behavior: ",
        "  Suggested assertion: ",
        "  Next: write the test, then run",
        "  Repair attempt: ",
        "  Machine-readable details (JSON): ",
    ] {
        assert!(
            !stdout.contains(repeated),
            "the card repeats `{repeated}` from the start summary:\n{stdout}"
        );
    }
    assert_eq!(
        stdout.matches("ripr continue ").count(),
        1,
        "the continue command must print once:\n{stdout}"
    );
    within("ripr repair start (stdout)", &stdout, 1_450);
    Ok(())
}
