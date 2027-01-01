#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;
use std::path::{Path, PathBuf};

fn mixed_separator_paths() -> (PathBuf, PathBuf) {
    // A literal backslash survives inside a path on every host, so the
    // normalization is pinned even where the OS join never mixes.
    let dir = PathBuf::from("/Repo/out\\Reports");
    (dir.join("start-here.json"), dir.join("start-here.md"))
}

#[test]
fn preflight_recovery_preserves_markdown_backticks_and_discloses_unsupported_forms() {
    let command = "ripr first-pr --root 'owner'\\''s `repo`' --base HEAD --head HEAD";
    let packet = serde_json::json!({
        "preflight": {
            "status": "needs_attention", "mode": "write",
            "recovery_commands": [command, "ripr first-pr --root $(whoami)"],
        },
    });
    let mut out = String::new();
    render_preflight_markdown("first-pr", &packet, &mut out);
    assert!(
        out.contains(&crate::output::markdown::code_span(command)),
        "{out}"
    );
    assert!(out.contains("Recovery step 1 (PowerShell):"), "{out}");
    assert!(!out.contains("Recovery step 2 (PowerShell):"), "{out}");
    assert!(
        out.contains(crate::output::markdown::POWERSHELL_UNAVAILABLE_DISCLOSURE),
        "{out}"
    );
}

#[test]
fn preflight_recovery_keeps_legacy_and_withholds_multiline_commands() {
    let legacy = serde_json::json!({
        "preflight": {
            "status": "needs_attention", "mode": "write",
            "next_command": "Choose a head, then rerun `ripr first-pr`.",
        },
    });
    let mut out = String::new();
    render_preflight_markdown("first-pr", &legacy, &mut out);
    assert!(
        out.contains("Next command: Choose a head, then rerun `ripr first-pr`."),
        "{out}"
    );
    assert!(!out.contains("Recovery step"), "{out}");

    let packet = serde_json::json!({
        "preflight": {
            "status": "needs_attention", "mode": "write",
            "next_command": "legacy prose",
            "recovery_guidance": "Commit PR work before rerunning.",
            "recovery_commands": ["ripr first-pr --root .", "ripr first-pr --root 'line\nbreak'"],
        },
    });
    out.clear();
    render_preflight_markdown("first-pr", &packet, &mut out);
    assert!(
        out.contains("Recovery: Commit PR work before rerunning."),
        "{out}"
    );
    let unchanged_claimed = if cfg!(windows) {
        out.contains("It runs unchanged in cmd.exe, PowerShell, and Git Bash.")
    } else {
        out.contains("It runs unchanged in Bash and PowerShell")
    };
    assert!(unchanged_claimed, "{out}");
    assert!(
        out.contains("Recovery step 2 unavailable: use a single-line root/ref alias"),
        "{out}"
    );
    assert!(!out.contains("line break"), "{out}");
    assert!(!out.contains("legacy prose"), "{out}");
}

#[test]
fn cli_summary_renders_stable_separators() {
    let (json_path, markdown_path) = mixed_separator_paths();
    let packet = serde_json::json!({
        "selected": {"state": "no_action", "reason": "nothing to do"},
    });
    let summary = start_here_cli_summary("first-pr", &packet, &json_path, &markdown_path);
    assert!(summary.contains("Start here: /Repo/out/Reports/start-here.md"));
    assert!(summary.contains(
        "Artifacts: `/Repo/out/Reports/start-here.json`, `/Repo/out/Reports/start-here.md`"
    ));
    assert!(!summary.contains('\\'));
}

#[test]
fn cli_summary_labels_blocked_source_currentness_as_manual_review() {
    let packet = serde_json::json!({
        "status": "blocked",
        "selected": {
            "state": "blocked_artifact",
            "output_state": "missing_artifacts",
            "reason_code": "source_currentness_unavailable",
            "message": "The check has no finding that comes with a ready repair.",
            "next_command": "ripr check --root . --base main --format human-full"
        }
    });
    let summary = start_here_cli_summary(
        "first-pr",
        &packet,
        Path::new("target/ripr/reports/start-here.json"),
        Path::new("target/ripr/reports/start-here.md"),
    );
    assert!(
        summary.contains("State: manual review needed\n"),
        "{summary}"
    );
    assert!(!summary.contains("State: blocked artifact\n"), "{summary}");
}

fn missing_artifact_packet(command: &str) -> Value {
    serde_json::json!({
        "selected": {
            "state": "missing_artifact",
            "artifact": {"label": "Repo exposure report"},
            "regeneration_command": command,
        }
    })
}

#[test]
fn cli_summary_pairs_redirect_regeneration_with_labeled_shell_forms() {
    let bash = "ripr check --root . --mode instant --format repo-exposure-json > target/ripr/reports/repo-exposure.json";
    let summary = start_here_cli_summary(
        "first-pr",
        &missing_artifact_packet(bash),
        Path::new("target/ripr/reports/start-here.json"),
        Path::new("target/ripr/reports/start-here.md"),
    );
    assert!(summary.contains(&format!("Regeneration command (Bash): `{bash}`")));
    assert!(summary.contains("Regeneration command (PowerShell): `"));
    assert!(summary.contains("WriteAllText"));
    assert!(summary.contains("UTF8Encoding"));
    assert!(!summary.contains("Regeneration command: `"), "{summary}");
}

#[test]
fn recovery_command_pair_keeps_bash_first_on_every_host() -> Result<(), String> {
    // #7387: both labeled forms print, but the Bash form must stay
    // first on every host — the `(PowerShell)` label pairs the variant
    // with the command line before it (paste-extractor contract in
    // crates/ripr/tests/printed_command_paste.rs), so host-dependent
    // reordering mis-pastes the raw Bash form into PowerShell. Resolve
    // both label positions so a missing form fails the test instead of
    // passing vacuously on `None < Some(_)`.
    let bash = "ripr check --root . --mode instant --format repo-exposure-json > target/ripr/reports/repo-exposure.json";
    let mut out = String::new();
    push_recovery_command(&mut out, "Regeneration command", bash);
    let bash_at = out
        .find("Regeneration command (Bash):")
        .ok_or_else(|| out.clone())?;
    let powershell_at = out
        .find("Regeneration command (PowerShell):")
        .ok_or_else(|| out.clone())?;
    assert!(bash_at < powershell_at, "{out}");
    Ok(())
}

#[test]
fn markdown_pairs_redirect_regeneration_with_labeled_shell_bullets() {
    let bash = "ripr check --root . --mode instant --format repo-exposure-json > target/ripr/reports/repo-exposure.json";
    let selected = serde_json::json!({
        "regeneration_command": bash,
        "also_missing": [{"label": "Gap decision ledger"}],
    });
    for (command, alternate) in [("first-pr", "start-here"), ("start-here", "first-pr")] {
        let mut out = String::new();
        render_missing_artifact_markdown(command, &selected, &mut out);
        assert!(out.contains(&format!("- Regeneration command (Bash): `{bash}`")));
        assert!(out.contains("- Regeneration command (PowerShell): `"));
        assert!(out.contains("WriteAllText"));
        assert!(!out.contains("- Regeneration command: `"), "{out}");
        assert!(
            out.contains(&format!("Later steps (rerun `ripr {command}`")),
            "{out}"
        );
        assert!(!out.contains(&format!("rerun `ripr {alternate}`")), "{out}");
    }
}

#[test]
fn cli_summary_splits_compound_bridge_into_powershell_steps() {
    let bash = "ripr check --root . --base origin/main --json > target/ripr/reports/check.json && ripr reports gap-ledger --check-output target/ripr/reports/check.json --root . --out target/ripr/reports/gap-decision-ledger.json --out-md target/ripr/reports/gap-decision-ledger.md";
    let packet = missing_artifact_packet(bash);
    let summary = start_here_cli_summary(
        "first-pr",
        &packet,
        Path::new("target/ripr/reports/start-here.json"),
        Path::new("target/ripr/reports/start-here.md"),
    );
    assert!(summary.contains(&format!("Regeneration command (Bash): `{bash}`")));
    assert!(summary.contains("Regeneration command (PowerShell 1/2): `"));
    assert!(summary.contains("Regeneration command (PowerShell 2/2): `"));
    assert!(summary.contains("WriteAllText"));
}

#[test]
fn cli_summary_under_emits_untranslatable_compound() {
    let bash = "ripr check --root $(whoami) --json > check.json && ripr reports gap-ledger --out ledger.json";
    let packet = missing_artifact_packet(bash);
    let summary = start_here_cli_summary(
        "first-pr",
        &packet,
        Path::new("target/ripr/reports/start-here.json"),
        Path::new("target/ripr/reports/start-here.md"),
    );
    assert!(summary.contains(&format!("Regeneration command: `{bash}`")));
    assert!(!summary.contains("(PowerShell"));
}

#[test]
fn cli_summary_leaves_plain_regeneration_without_powershell_line() {
    let bash = "ripr reports gap-ledger --repo-exposure target/ripr/reports/repo-exposure.json --out target/ripr/reports/gap-decision-ledger.json --out-md target/ripr/reports/gap-decision-ledger.md";
    let summary = start_here_cli_summary(
        "first-pr",
        &missing_artifact_packet(bash),
        Path::new("target/ripr/reports/start-here.json"),
        Path::new("target/ripr/reports/start-here.md"),
    );
    assert!(summary.contains(&format!("Regeneration command: `{bash}`")));
    assert!(!summary.contains("(PowerShell)"));
}
