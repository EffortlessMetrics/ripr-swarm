//! Pin the protected PR qualification event at the workflow boundary.
//!
//! Draft, Ready, push and ordinary-label activity must not create the required
//! `Ripr Rust Small Result` check. An explicit `merge-ready` label event is the
//! only pull-request admission event; queue and explicit manual authorities remain separate. The PR
//! staleness watchdog is alert-only: it must never qualify a Ready head by
//! dispatching the protected workflow on its branch (#4986).

use std::fs;
use std::path::Path;

const WORKFLOW: &str = ".github/workflows/routed-rust.yml";
const EXPECTED_EVENT_DECLARATIONS: &[&str] = &[
    "on:",
    "  pull_request:",
    "    types: [labeled]",
    "  merge_group:",
    "    types: [checks_requested]",
    "  workflow_dispatch:",
    "    inputs:",
    "      mode:",
    "        description: Ordinary PR admission, full history-sync proof, or full main qualification",
    "        required: true",
    "        type: choice",
    "        options:",
    "          - pr-admission",
    "          - history-sync",
    "          - main-qualification",
    "      pr_number:",
    "        description: Same-repository PR number for either PR mode; empty for main",
    "        required: false",
    "        type: string",
    "      expected_head:",
    "        description: Full reviewed PR head for either PR mode; empty for main",
    "        required: false",
    "        type: string",
];
const EXPECTED_CONCURRENCY_GROUP: &str = "  group: ${{ github.event_name == 'workflow_dispatch' && (inputs.mode == 'pr-admission' || inputs.mode == 'history-sync') && format('{0}-{1}-pr-dispatch', github.workflow, github.ref) || github.event_name == 'pull_request' && github.event.label.name != 'merge-ready' && format('{0}-{1}-nonrequest-{2}', github.workflow, github.event.pull_request.number, github.run_id) || format('{0}-{1}-{2}', github.workflow, github.event.pull_request.number || github.ref, github.event_name) }}";
const EXPECTED_CANCEL_IN_PROGRESS: &str = "  cancel-in-progress: ${{ github.event_name == 'pull_request' || (github.event_name == 'workflow_dispatch' && (inputs.mode == 'pr-admission' || inputs.mode == 'history-sync')) }}";
const REQUIRED_CONTEXT: &str = "Ripr Rust Small Result";
/// The only name expression that can post the required context: queue/manual
/// runs and an explicit merge-ready request. Every other label event posts a
/// different name; a skipped job would report success for a static name.
const EXPECTED_RESULT_NAME: &str = "${{ (github.event_name != 'pull_request' || github.event.label.name == 'merge-ready') && 'Ripr Rust Small Result' || 'Merge-ready Nonrequest' }}";
const WATCHDOG: &str = ".github/workflows/pr-staleness-watchdog.yml";
/// Executable (non-comment) fragments that would let the watchdog start or
/// authorize a workflow run.
const WATCHDOG_DISPATCH_FRAGMENTS: &[&str] = &["actions: write", "gh workflow run", "/dispatches"];

/// Read a workflow from the repository root above the xtask package.
fn repo_file(path: &str) -> Result<String, String> {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = manifest
        .parent()
        .ok_or_else(|| "xtask package has a repository parent".to_string())?;
    fs::read_to_string(root.join(path)).map_err(|error| error.to_string())
}

/// Read the candidate workflow from the repository root above the xtask package.
fn workflow_source() -> Result<String, String> {
    repo_file(WORKFLOW)
}

/// Return every dispatch-capable fragment present on a non-comment line.
fn watchdog_dispatch_fragments(source: &str) -> Vec<&'static str> {
    let executable: Vec<&str> = source
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .collect();
    WATCHDOG_DISPATCH_FRAGMENTS
        .iter()
        .copied()
        .filter(|fragment| executable.iter().any(|line| line.contains(fragment)))
        .collect()
}

/// Return the exact event declaration lines, excluding comments and blank lines.
fn event_declarations(source: &str) -> Result<Vec<&str>, String> {
    let events = source
        .split_once("\npermissions:\n")
        .map(|(events, _)| events)
        .ok_or_else(|| "workflow keeps permissions after event declarations".to_string())?;

    Ok(events
        .lines()
        .skip_while(|line| *line != "on:")
        .filter_map(|line| {
            let line = line.trim_end();
            if line.is_empty() || line.trim_start().starts_with('#') {
                None
            } else {
                Some(line)
            }
        })
        .collect())
}

/// Read a direct static job name from the `jobs` mapping.
///
/// Direct job keys have exactly two leading spaces and direct job fields have
/// four. More deeply indented block-scalar text therefore cannot impersonate a
/// sibling job or its `name` field.
fn direct_job_field<'a>(source: &'a str, job: &str, field: &str) -> Option<&'a str> {
    let target = format!("  {job}:");
    let prefix = format!("    {field}: ");
    let mut in_jobs = false;
    let mut in_target = false;

    for raw_line in source.lines() {
        let line = raw_line.trim_end();
        if line == "jobs:" {
            in_jobs = true;
            continue;
        }
        if !in_jobs {
            continue;
        }
        if !line.is_empty() && !line.starts_with(' ') {
            break;
        }

        let direct_job = line.starts_with("  ")
            && !line.starts_with("   ")
            && line.ends_with(':')
            && !line.trim_start().starts_with('#');
        if direct_job {
            if in_target {
                return None;
            }
            in_target = line == target;
            continue;
        }

        if in_target && let Some(value) = line.strip_prefix(&prefix) {
            return Some(value.trim());
        }
    }

    None
}

/// Read a direct static job name from the `jobs` mapping.
fn direct_job_name<'a>(source: &'a str, job: &str) -> Option<&'a str> {
    direct_job_field(source, job, "name")
}

/// Read the direct static name emitted by the required result job.
fn terminal_context(source: &str) -> Option<&str> {
    direct_job_name(source, "result")
}

#[test]
fn required_pr_context_is_withheld_until_merge_ready() -> Result<(), String> {
    let source = workflow_source()?;

    assert_eq!(
        event_declarations(&source)?,
        EXPECTED_EVENT_DECLARATIONS,
        "protected workflow must expose only the retained label request, native queue, and manual authorities",
    );
    assert!(source.contains(EXPECTED_CONCURRENCY_GROUP));
    assert!(source.contains(EXPECTED_CANCEL_IN_PROGRESS));
    assert_eq!(terminal_context(&source), Some(EXPECTED_RESULT_NAME));
    assert!(EXPECTED_RESULT_NAME.contains(REQUIRED_CONTEXT));
    assert!(!source.contains("Ripr Rust Small Ignored Label Event"));
    assert!(!source.contains("github.event.pull_request.draft"));
    Ok(())
}

#[test]
fn contract_rejects_draft_or_mutation_triggers() -> Result<(), String> {
    let source = workflow_source()?;
    let changed = source.replace("types: [labeled]", "types: [labeled, synchronize]");
    assert_ne!(changed, source, "trigger mutation must engage");
    assert_ne!(
        event_declarations(&changed)?,
        EXPECTED_EVENT_DECLARATIONS,
        "synchronize must violate the protected event law",
    );
    Ok(())
}

#[test]
fn contract_rejects_disabled_ready_cancellation() -> Result<(), String> {
    let source = workflow_source()?;
    let changed = source.replace(EXPECTED_CANCEL_IN_PROGRESS, "  cancel-in-progress: false");
    assert_ne!(changed, source, "cancellation mutation must engage");
    assert!(
        !changed.contains(EXPECTED_CANCEL_IN_PROGRESS),
        "mutation must remove the pinned Ready-run cancellation expression"
    );
    Ok(())
}

#[test]
fn explicit_dispatch_concurrency_cannot_target_an_unvalidated_pr_number() -> Result<(), String> {
    let source = workflow_source()?;
    assert!(source.contains(EXPECTED_CONCURRENCY_GROUP));
    assert!(!EXPECTED_CONCURRENCY_GROUP.contains("inputs.pr_number"));
    assert!(!EXPECTED_CONCURRENCY_GROUP.contains("inputs.expected_head"));
    let widened = source.replace(
        "format('{0}-{1}-pr-dispatch', github.workflow, github.ref)",
        "format('{0}-{1}-pr-dispatch', github.workflow, inputs.pr_number)",
    );
    assert_ne!(widened, source, "wrong-PR cancellation mutant must engage");
    assert!(!widened.contains(EXPECTED_CONCURRENCY_GROUP));
    Ok(())
}

#[test]
fn contract_rejects_a_noncanonical_terminal_context() -> Result<(), String> {
    let source = workflow_source()?;
    // A static required name would be skipped-as-success on ordinary labels.
    let changed = source.replace(
        &format!("  result:\n    # Static `Ripr Rust Small Result` only for queue/manual runs and an explicit\n    # merge-ready request. Any other pull_request label event is a nonrequest\n    # under a different name so the required context is never satisfied by it.\n    name: {EXPECTED_RESULT_NAME}"),
        "  result:\n    name: Ripr Rust Small Result",
    );
    assert_ne!(changed, source, "result-name mutation must engage");
    assert_ne!(
        terminal_context(&changed),
        Some(EXPECTED_RESULT_NAME),
        "a static result name must violate the required-context contract",
    );
    let widened = source.replace("label.name == 'merge-ready') &&", "label.name != '') &&");
    assert_ne!(widened, source, "request-label mutation must engage");
    assert_ne!(terminal_context(&widened), Some(EXPECTED_RESULT_NAME));
    Ok(())
}

#[test]
fn block_scalar_decoy_cannot_hide_a_renamed_result_job() {
    let source = "jobs:\n  route:\n    run: |\n      result:\n        name: Ripr Rust Small Result\n  result:\n    name: Ripr Rust Small Draft Result\n";
    assert_eq!(
        terminal_context(source),
        Some("Ripr Rust Small Draft Result")
    );
}

#[test]
fn staleness_watchdog_reports_without_dispatching() -> Result<(), String> {
    let source = repo_file(WATCHDOG)?;
    assert!(
        source.contains("REQUIRED_CHECK: Ripr Rust Small Result"),
        "watchdog must still sweep for the exact required context",
    );
    assert_eq!(
        watchdog_dispatch_fragments(&source),
        Vec::<&str>::new(),
        "watchdog must only observe requests submitted through the installed PR interface",
    );
    Ok(())
}

/// The required check run appears only when `result` starts, so a queued or
/// running current PR request can have no required check yet. A retry through
/// either interface supersedes it, even when older work has not been cancelled.
const WATCHDOG_IN_FLIGHT_QUERY: &str = "actions/workflows/routed-rust.yml/runs?head_sha=$2";
const WATCHDOG_IN_FLIGHT_LOOKUP: &str =
    r#"request="$(routed_result "$number" "$head_sha" "$head_ref" "$live_history")""#;

fn watchdog_reports_in_flight_before_dark(source: &str) -> bool {
    let Some(lookup) = source.find(WATCHDOG_IN_FLIGHT_LOOKUP) else {
        return false;
    };
    let Some(dark) = source.find("dark=$((dark + 1))") else {
        return false;
    };
    let Some(newest) = source.find("max_by(.run_number)") else {
        return false;
    };
    let Some(active) = source.find("elif .status != \"completed\"") else {
        return false;
    };
    source.contains(WATCHDOG_IN_FLIGHT_QUERY)
        && source.contains("  actions: read\n")
        && newest < active
        && lookup < dark
}

#[test]
fn staleness_watchdog_does_not_call_an_in_flight_run_dark() -> Result<(), String> {
    let source = repo_file(WATCHDOG)?;
    assert!(
        watchdog_reports_in_flight_before_dark(&source),
        "watchdog must observe both interfaces and decide the newest request before reporting DARK",
    );
    Ok(())
}

#[test]
fn contract_rejects_a_watchdog_without_the_in_flight_check() -> Result<(), String> {
    let source = repo_file(WATCHDOG)?;
    let changed = source.replace(WATCHDOG_IN_FLIGHT_LOOKUP, r#"request="missing""#);
    assert_ne!(changed, source, "in-flight mutation must engage");
    assert!(
        !watchdog_reports_in_flight_before_dark(&changed),
        "a watchdog that skips the in-flight run check must violate the contract",
    );
    Ok(())
}

#[test]
fn contract_rejects_a_legacy_only_watchdog_inventory() -> Result<(), String> {
    let source = repo_file(WATCHDOG)?;
    let changed = source.replace(
        WATCHDOG_IN_FLIGHT_QUERY,
        "actions/workflows/routed-rust.yml/runs?event=pull_request&head_sha=$2",
    );
    assert_ne!(changed, source, "event-filter mutation must engage");
    assert!(!watchdog_reports_in_flight_before_dark(&changed));
    Ok(())
}

#[test]
fn contract_rejects_active_work_taking_precedence_over_newer_requests() -> Result<(), String> {
    let source = repo_file(WATCHDOG)?;
    let changed = source.replacen(
        "max_by(.run_number)",
        "map(select(.status != \"completed\")) | first",
        1,
    );
    assert_ne!(changed, source, "newest-request mutation must engage");
    assert!(!watchdog_reports_in_flight_before_dark(&changed));
    Ok(())
}

/// A conflicting (`dirty`) PR silently gets zero `pull_request` runs:
/// `routed-rust.yml` evaluates from the merge ref, which does not exist while
/// the PR conflicts (#7079). The report must carry each PR's `mergeable_state`
/// so the conflicted dark mode ("merge main first") is distinguishable from a
/// dropped delivery ("re-toggle Draft -> Ready").
const WATCHDOG_MERGEABLE_STATE_QUERY: &str = "repos/$REPOSITORY/pulls/$number";
const WATCHDOG_MERGEABLE_STATE_COLUMN: &str = "| PR | head | mergeable_state | disposition |";

fn watchdog_reports_mergeable_state(source: &str) -> bool {
    source.contains(WATCHDOG_MERGEABLE_STATE_QUERY)
        && source.contains(".mergeable_state")
        && source.contains(WATCHDOG_MERGEABLE_STATE_COLUMN)
        && source.contains("DARK (conflicted)")
}

#[test]
fn staleness_watchdog_reports_mergeable_state() -> Result<(), String> {
    let source = repo_file(WATCHDOG)?;
    assert!(
        watchdog_reports_mergeable_state(&source),
        "watchdog must report each PR's mergeable_state so a conflicted dark head is distinguishable from a dropped delivery",
    );
    Ok(())
}

#[test]
fn contract_rejects_a_watchdog_without_mergeable_state() -> Result<(), String> {
    let source = repo_file(WATCHDOG)?;
    let changed = source.replace(
        WATCHDOG_MERGEABLE_STATE_QUERY,
        "repos/$REPOSITORY/issues/$number",
    );
    assert_ne!(changed, source, "mergeable-state mutation must engage");
    assert!(
        !watchdog_reports_mergeable_state(&changed),
        "a watchdog that stops reading the single-PR mergeable_state must violate the contract",
    );
    Ok(())
}

#[test]
fn contract_rejects_a_dispatching_watchdog() -> Result<(), String> {
    let source = repo_file(WATCHDOG)?;
    let changed = source
        .replace("  contents: read\n", "  contents: read\n  actions: write\n")
        .replace(
            "          set -euo pipefail\n",
            "          set -euo pipefail\n          gh workflow run routed-rust.yml --ref=\"$head_ref\"\n",
        );
    assert_ne!(changed, source, "dispatch mutation must engage");
    assert_eq!(
        watchdog_dispatch_fragments(&changed),
        vec!["actions: write", "gh workflow run"],
        "a restored dispatch path must violate the alert-only contract",
    );
    Ok(())
}

// Development review is session-owned under #4984/#4842. Keep the existing
// required caller's bootstrap controls above until the protected cutover, but
// do not restore any automatic advisory review subscriber alongside it.
fn parsed_types(source: &str) -> Result<Vec<String>, String> {
    repo_policy::routed_rust_pull_request_types(source)
        .ok_or_else(|| "workflow declares auditable on.pull_request.types".to_owned())
}

fn publication_events(config: &str) -> Result<Vec<String>, String> {
    let config: toml::Value = toml::from_str(config).map_err(|error| error.to_string())?;
    config
        .get("gate")
        .and_then(|gate| gate.get("post_review_on"))
        .and_then(toml::Value::as_array)
        .ok_or_else(|| "explicit gate.post_review_on required".to_owned())?
        .iter()
        .map(|event| {
            event
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| "publication event is a string".to_owned())
        })
        .collect()
}

fn retained_publication_contract(config: &str) -> Result<(), String> {
    let mut events = publication_events(config)?;
    events.sort();
    if events != ["opened", "reopened", "synchronize"] {
        return Err(format!(
            "retained UB publication events changed: {events:?}"
        ));
    }
    Ok(())
}

#[test]
fn retained_review_configuration_preserves_publication_policy() -> Result<(), String> {
    retained_publication_contract(&repo_file(".ub-review.toml")?)
}

#[test]
fn retained_publication_policy_rejects_missing_changed_and_malformed_events() -> Result<(), String>
{
    let config = repo_file(".ub-review.toml")?;
    retained_publication_contract(&config)?;
    for event in ["opened", "synchronize", "reopened"] {
        let changed = config.replacen(&format!("\"{event}\""), "\"unexpected\"", 1);
        assert_ne!(changed, config, "publication mutation must engage");
        assert!(retained_publication_contract(&changed).is_err());
    }
    for config in [
        "[gate]\nrequired_check = 'ub-review/gate'\n",
        "[gate]\npost_review_on = 'opened'\n",
        "[gate]\npost_review_on = ['opened', 'reopened', 7]\n",
        "[gate]\npost_review_on = ['opened', 'reopened', 'synchronize', 'opened']\n",
    ] {
        assert!(retained_publication_contract(config).is_err());
    }
    Ok(())
}

#[test]
fn advisory_review_actions_are_retired_without_removing_review_configuration() -> Result<(), String>
{
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or_else(|| "xtask package has a repository parent".to_string())?;
    for name in ["ub-review.yml", "ub-review.yaml", "droid.yml", "droid.yaml"] {
        assert!(
            !root
                .join(".github/workflows")
                .join(name)
                .try_exists()
                .map_err(|error| error.to_string())?,
            "{name}: development review belongs in the session"
        );
    }
    let config: toml::Value =
        toml::from_str(&repo_file(".ub-review.toml")?).map_err(|error| error.to_string())?;
    assert!(
        config.get("repo").is_some(),
        "retain tool configuration for explicit review"
    );
    assert!(!repo_file(".factory/skills/review-guidelines/SKILL.md")?.is_empty());
    Ok(())
}

#[test]
fn event_parser_ignores_decoys_outside_pull_request() -> Result<(), String> {
    let source = "# types: [ready_for_review]\non:\n  workflow_dispatch:\n    inputs:\n      types: [ready_for_review]\n  pull_request:\n    types: ['opened', \"synchronize\", reopened] # real events\njobs:\n  decoy:\n    run: |\n      types: [ready_for_review]\n";
    assert_eq!(parsed_types(source)?, ["opened", "synchronize", "reopened"]);
    assert!(
        repo_policy::routed_rust_pull_request_types(
            "jobs:\n  decoy:\n    run: |\n      types: [ready_for_review]\n"
        )
        .is_none()
    );
    Ok(())
}

#[test]
fn unauditable_event_layouts_fail_closed() {
    for source in [
        "on:\n  pull_request:\n",
        "on:\n  pull_request:\n    types:\n      - opened\n",
        "on:\n  pull_request:\n    types: [opened\n",
        "on:\n  pull_request:\n    types: ['opened\"]\n",
    ] {
        assert!(repo_policy::routed_rust_pull_request_types(source).is_none());
    }
}

#[test]
fn contract_rejects_replacing_required_merge_ready_admission() -> Result<(), String> {
    let source = workflow_source()?;
    let changed = source.replace("types: [labeled]", "types: [opened]");
    assert_ne!(changed, source, "required-admission mutation engages");
    assert_ne!(event_declarations(&changed)?, EXPECTED_EVENT_DECLARATIONS);
    assert_ne!(parsed_types(&changed)?, ["labeled"]);
    Ok(())
}

#[test]
fn automatic_droid_review_is_retired() -> Result<(), String> {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = manifest
        .parent()
        .ok_or_else(|| "xtask package has a repository parent".to_string())?;
    for path in [
        ".github/workflows/droid-review.yml",
        ".github/workflows/droid-review.yaml",
    ] {
        assert!(
            !root
                .join(path)
                .try_exists()
                .map_err(|error| error.to_string())?,
            "{path}: automatic Droid review was retired under #5086"
        );
    }
    // The separately purposed security scan is not a development review loop.
    let path = ".github/workflows/droid-security-scan.yml";
    assert!(
        !repo_file(path)?.is_empty(),
        "{path}: retained Droid workflow is required"
    );
    Ok(())
}
