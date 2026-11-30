//! The selected release audit keeps the real cut judgment and exact-head check.
//! These controls execute the workflow's Bash with local, read-only API fixtures.

#![cfg(unix)]

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

const WORKFLOW: &str = include_str!("../../.github/workflows/hard-cut-watch.yml");
const CHECKER: &str =
    include_str!("../../.github/actions/pr-candidate-admission/release_cut_admission.py");
const PURPOSE_STEP: &str = "Require an explicit release or incident question";
const WATCH_STEP: &str = "Judge the landed commit against the cut packet";
static NEXT: AtomicUsize = AtomicUsize::new(0);

fn step_script(source: &str, name: &str) -> Result<String, String> {
    let marker = format!("      - name: {name}\n");
    let [_, rest] = source.split(&marker).collect::<Vec<_>>()[..] else {
        return Err(format!("expected one {name} step"));
    };
    let step = rest.split("\n      - ").next().unwrap_or(rest);
    let (_, run) = step
        .split_once("        run: |\n")
        .ok_or_else(|| format!("{name} has no Bash body"))?;
    run.lines()
        .map(|line| {
            line.strip_prefix("          ")
                .or_else(|| line.is_empty().then_some(""))
                .ok_or_else(|| format!("{name} has an unscoped run line: {line}"))
        })
        .collect::<Result<Vec<_>, _>>()
        .map(|lines| lines.join("\n"))
}

struct Fixture(PathBuf);

impl Fixture {
    fn cleanup(self) -> Result<(), String> {
        std::fs::remove_dir_all(&self.0)
            .map_err(|error| format!("cleaning fixture {}: {error}", self.0.display()))
    }
}

fn cleanup(fixtures: Vec<Fixture>) -> Result<(), String> {
    for fixture in fixtures {
        fixture.cleanup()?;
    }
    Ok(())
}

struct Outcome {
    code: i32,
    summary: String,
    requests: usize,
}

fn run(
    fixtures: &mut Vec<Fixture>,
    script: &str,
    reference: &str,
    purpose: &str,
    active: bool,
    product_moved: bool,
    api_failure: bool,
) -> Result<Outcome, String> {
    use std::os::unix::fs::PermissionsExt;

    let root = std::env::temp_dir().join(format!(
        "ripr-cut-watch-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&root)
        .map_err(|error| format!("creating fixture {}: {error}", root.display()))?;
    eprintln!("Hard-cut audit fixture: {}", root.display());
    fixtures.push(Fixture(root.clone()));
    let root = &root;
    let setup = || -> std::io::Result<()> {
        std::fs::write(root.join("audit.sh"), script)?;
        std::fs::create_dir(root.join("policy"))?;
        std::fs::create_dir_all(root.join(".github/actions/pr-candidate-admission"))?;
        std::fs::write(
            root.join(".github/actions/pr-candidate-admission/release_cut_admission.py"),
            CHECKER,
        )?;
        // The live packet legitimately changes during a release. Keep fixture
        // state independent so activating that packet cannot invalidate tests.
        let packet = format!(
            r#"{{
  "schema_version": "1",
  "kind": "ripr_release_cut_admission",
  "release": "0.11.0",
  "state": "{}",
  "generation": "audit-fixture",
  "controller_issue": 5114,
  "selection_issue": 2766,
  "observed_main": {{"sha": "{}", "tree": "{}"}},
  "admitted": [],
  "non_claims": ["Local read-only workflow fixture; not a release receipt."]
}}"#,
            if active { "active" } else { "inactive" },
            "b".repeat(40),
            "d".repeat(40),
        );
        std::fs::write(root.join("policy/release-hard-cut-admission.json"), packet)?;
        let extra = if product_moved {
            ",{\"filename\":\"src/lib.rs\"}"
        } else {
            ""
        };
        std::fs::write(
            root.join("compare.json"),
            format!(
                "{{\"status\":\"ahead\",\"commits\":[{{\"parents\":[{{\"sha\":\"{}\"}}]}}],\"files\":[{{\"filename\":\"policy/release-hard-cut-admission.json\"}}{extra}]}}",
                "b".repeat(40),
            ),
        )?;
        std::fs::write(
            root.join("gh"),
            r#"#!/usr/bin/env bash
set -eu
[[ "$#" == 2 && "$1" == api && "$2" == "repos/example/repo/compare/$(printf 'b%.0s' {1..40})...$(printf 'c%.0s' {1..40})" ]] || exit 88
printf '%s\n' "$2" >> "$FIXTURE_ROOT/requests"
[ "$API_FAILURE" != true ] || exit 1
cat "$FIXTURE_ROOT/compare.json"
"#,
        )?;
        std::fs::set_permissions(root.join("gh"), std::fs::Permissions::from_mode(0o700))?;
        Ok(())
    };
    setup().map_err(|error| error.to_string())?;
    let path = std::env::join_paths(std::iter::once(root.clone()).chain(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    )))
    .map_err(|error| error.to_string())?;
    let output = Command::new("bash")
        .args(["-e", "-o", "pipefail", "-c", script])
        .current_dir(root)
        .env("PATH", path)
        .env("TMPDIR", root)
        .env("FIXTURE_ROOT", root)
        .env("GITHUB_REF", reference)
        .env("AUDIT_PURPOSE", purpose)
        .env("GITHUB_STEP_SUMMARY", root.join("summary"))
        .env("REPOSITORY", "example/repo")
        .env("HEAD_SHA", "c".repeat(40))
        .env("GH_TOKEN", "local-read-only-fixture")
        .env("API_FAILURE", if api_failure { "true" } else { "false" })
        .output()
        .map_err(|error| error.to_string())?;
    for (name, bytes) in [
        ("stdout.log", &output.stdout),
        ("stderr.log", &output.stderr),
    ] {
        std::fs::write(root.join(name), bytes).map_err(|error| error.to_string())?;
    }
    Ok(Outcome {
        code: output
            .status
            .code()
            .ok_or_else(|| "audit ended by signal".to_string())?,
        summary: std::fs::read_to_string(root.join("summary")).unwrap_or_default(),
        requests: std::fs::read_to_string(root.join("requests"))
            .map_or(0, |text| text.lines().count()),
    })
}

#[test]
fn audit_is_explicit_and_preserves_the_exact_control_tip_check() {
    let events = WORKFLOW
        .split_once("\non:\n")
        .and_then(|(_, rest)| rest.split_once("\nconcurrency:\n"))
        .map(|(events, _)| events.trim_end());
    assert_eq!(
        events,
        Some(
            "  workflow_dispatch:\n    inputs:\n      release_or_incident:\n        description: Exact release or incident question this selected audit must answer.\n        type: string\n        required: true"
        ),
    );
    assert_eq!(
        WORKFLOW.matches("    name: Hard-cut main watch\n").count(),
        1
    );
    assert_eq!(
        WORKFLOW
            .matches("          HEAD_SHA: ${{ github.sha }}\n")
            .count(),
        1
    );
    assert_eq!(
        WORKFLOW
            .matches("          AUDIT_PURPOSE: ${{ inputs.release_or_incident }}\n")
            .count(),
        1
    );
    assert!(
        WORKFLOW.contains("group: hard-cut-watch-${{ github.sha }}\n  cancel-in-progress: false")
    );
    assert!(!WORKFLOW.contains("continue-on-error"));
    assert!(!WORKFLOW.contains("          ref:"));
    assert!(!WORKFLOW.contains("        if:"));
}

#[test]
fn purpose_guard_executes_before_the_audit_and_refuses_unselected_runs() -> Result<(), String> {
    let mut fixtures = Vec::new();
    let purpose_position = WORKFLOW.find(PURPOSE_STEP).ok_or("missing purpose guard")?;
    let watch_position = WORKFLOW.find(WATCH_STEP).ok_or("missing audit")?;
    assert!(purpose_position < watch_position);
    let guard = step_script(WORKFLOW, PURPOSE_STEP)?;
    for (reference, purpose, expected) in [
        (
            "refs/heads/main",
            "#5391: inspect cut M and control tip C",
            0,
        ),
        (
            "refs/heads/topic",
            "#5391: inspect cut M and control tip C",
            1,
        ),
        (
            "refs/tags/release",
            "#5391: inspect cut M and control tip C",
            1,
        ),
        ("refs/heads/main", "", 1),
        ("refs/heads/main", " \t\n", 1),
    ] {
        let observed = run(
            &mut fixtures,
            &guard,
            reference,
            purpose,
            false,
            false,
            false,
        )?;
        assert_eq!(observed.code, expected, "{reference} {purpose:?}");
        assert_eq!(observed.requests, 0);
    }
    let no_main_guard = guard.replace("\"$GITHUB_REF\" == refs/heads/main && ", "");
    assert_ne!(no_main_guard, guard);
    assert_eq!(
        run(
            &mut fixtures,
            &no_main_guard,
            "refs/heads/topic",
            "selected",
            false,
            false,
            false
        )?
        .code,
        0
    );
    let no_purpose_guard = guard.replace(" && -n \"${AUDIT_PURPOSE//[[:space:]]/}\"", "");
    assert_ne!(no_purpose_guard, guard);
    assert_eq!(
        run(
            &mut fixtures,
            &no_purpose_guard,
            "refs/heads/main",
            "",
            false,
            false,
            false
        )?
        .code,
        0
    );
    cleanup(fixtures)
}

#[test]
fn real_whole_range_checker_and_native_failure_remain_required() -> Result<(), String> {
    let mut fixtures = Vec::new();
    let script = step_script(WORKFLOW, WATCH_STEP)?;
    let inactive = run(
        &mut fixtures,
        &script,
        "refs/heads/main",
        "selected",
        false,
        false,
        false,
    )?;
    assert_eq!(inactive.code, 0);
    assert_eq!(inactive.requests, 0);
    assert!(inactive.summary.contains("cut_inactive"));
    let control = run(
        &mut fixtures,
        &script,
        "refs/heads/main",
        "selected",
        true,
        false,
        false,
    )?;
    assert_eq!(control.code, 0);
    assert_eq!(control.requests, 1);
    assert!(control.summary.contains("cut_packet_control_update"));
    for api_failure in [false, true] {
        let refused = run(
            &mut fixtures,
            &script,
            "refs/heads/main",
            "selected",
            true,
            true,
            api_failure,
        )?;
        assert_eq!(refused.code, 1);
        assert_eq!(refused.requests, 1);
        assert!(refused.summary.contains("cut_main_moved"));
    }
    let discarded_exit = script.replace("rc=${PIPESTATUS[0]}", "rc=0");
    assert_ne!(discarded_exit, script);
    assert_eq!(
        run(
            &mut fixtures,
            &discarded_exit,
            "refs/heads/main",
            "selected",
            true,
            true,
            false
        )?
        .code,
        0
    );
    cleanup(fixtures)
}

#[test]
fn fixtures_survive_returned_errors_and_panics_until_explicit_cleanup() -> Result<(), String> {
    let mut paths = Vec::new();
    for panics in [false, true] {
        let root = std::env::temp_dir().join(format!(
            "ripr-cut-watch-retention-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        ));
        std::fs::create_dir(&root).map_err(|error| error.to_string())?;
        eprintln!("Hard-cut audit retention fixture: {}", root.display());
        let result = std::panic::catch_unwind(|| -> Result<(), String> {
            let _fixture = Fixture(root.clone());
            if panics {
                panic!("deliberate fixture-retention control");
            }
            Err("deliberate returned fixture error".to_string())
        });
        if panics {
            assert!(result.is_err());
        } else {
            assert!(
                matches!(result, Ok(Err(ref error)) if error == "deliberate returned fixture error")
            );
        }
        paths.push(root);
    }
    assert!(paths.iter().all(|path| path.is_dir()));
    cleanup(paths.iter().cloned().map(Fixture).collect())?;
    assert!(paths.iter().all(|path| !path.exists()));
    Ok(())
}
