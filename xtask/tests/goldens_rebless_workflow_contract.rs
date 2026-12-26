//! Pin the hosted golden re-bless route at the workflow boundary (#11736,
//! Proposal A).
//!
//! The route is the only automation allowed to write golden expected-files
//! without a human in the loop, so every decision that permits a bless must
//! live in workflow-layer code and must stay stricter than the merge-ref
//! classifier's normalized `formatting_only` label, with PR-authored code and
//! the write token in separate jobs. Breaking any invariant below should
//! fail here, not silently turn the route into a semantic-drift bless, a
//! head-branch executor, a fork writer, or an unconfirmed push:
//!
//! - checkout switched to `refs/pull/N/head` → `checkout_uses_the_merge_ref`
//!   fails on the pinned merge-ref expression (head-branch execution is the
//!   core forbidden shape);
//! - the judge trusting `golden-drift.json` alone → `judge_requires_the_byte
//!   _identity_witness` fails on the missing `git diff --no-index` marker;
//! - a partial or mixed-set bless (or accepting `status == "pass"`) →
//!   `judge_refuses_semantic_and_check_json_drift` fails on the warn /
//!   check.json-surface / semantic-array gates;
//! - the post-bless confirmation removed → `confirm_requires_a_clean_second
//!   _check` fails on the second `cargo xtask goldens check`;
//! - workflow-level write scope, workflow dispatch, review-thread mutation or
//!   third-party PR creation → `workflow_stays_inside_its_write_boundary`
//!   fails on the forbidden fragments;
//! - the write token or write scopes moving into the job that runs PR-authored
//!   code, or the publish job gaining a cargo step →
//!   `pr_code_and_write_token_live_in_separate_jobs`;
//! - the publish job dropping patch validation, or committing on top of the
//!   merge ref instead of the preflight head → `publish_validates_and_commits_on_the_head`;
//! - label edits returning to the re-arm path (GITHUB_TOKEN events start no
//!   workflows) → `re_arm_is_comment_only`;
//! - fork heads accepted or mergeability preflight dropped →
//!   `preflight_refuses_forks_and_conflicts` fails on the head-repo and
//!   mergeability markers;
//! - the allowlist budget row removed → `run_block_budget_is_registered`
//!   fails (and `cargo xtask check-workflows` fails the PR);
//! - the pinned toolchain step losing its `with: toolchain:` input, or moving
//!   it under `env:`, inside `run:`, or into a sibling step →
//!   `bless_installs_the_pinned_toolchain` fails; a block scalar or nested
//!   mapping under `with:` masquerading as the input, or a blank line
//!   splitting the step → `toolchain_parser_shapes` fails; scalar shapes are
//!   covered by `toolchain_scalar_shapes` (#14563).

use std::fs;
use std::path::Path;

const WORKFLOW: &str = ".github/workflows/goldens-rebless.yml";
const ALLOWLIST: &str = "policy/workflow_allowlist.txt";

/// `dtolnay/rust-toolchain` refs whose `action.yml` has no default for the
/// `toolchain` input, so a step pinned to one must pass `with: toolchain:` or
/// the action exits 1 with "'toolchain' is a required input" before any step
/// runs (#14563).
///
/// Verified against the action's refs: `683b588c…` is `refs/heads/master` and
/// `refs/tags/v1` and has no default. `refs/heads/stable` (`b725eda5…`),
/// `refs/heads/1.95`/`1.95.0` (`035fceb3…`) and the pinned commit
/// `4cda84d5…` all carry a toolchain default, so they need no input. This list
/// is maintained by hand: a new no-default ref must be added here.
const NO_DEFAULT_TOOLCHAIN_REFS: &[&str] = &["683b588c487a69d01f6c6ddf40f036ff682cc2c8"];

/// Executable (non-comment) fragments that would let the route gate,
/// dispatch, mutate review state, or exceed its write boundary.
const FORBIDDEN_FRAGMENTS: &[&str] = &[
    "actions: write",
    "gh workflow run",
    "create-pull-request",
    "resolveReviewThread",
    "write-all",
];

fn repo_file(path: &str) -> Result<String, String> {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = manifest
        .parent()
        .ok_or_else(|| "xtask package has a repository parent".to_string())?;
    fs::read_to_string(root.join(path)).map_err(|error| error.to_string())
}

/// Executable lines only: comment prose may explain the contract without
/// satisfying it. Leading indentation is preserved so scope-level checks can
/// tell a workflow-level write from a job-level one.
fn executable_lines(source: &str) -> Vec<&str> {
    source
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .collect()
}

fn require(lines: &[&str], needle: &str, why: &str) -> Result<(), String> {
    if lines.iter().any(|line| line.contains(needle)) {
        return Ok(());
    }
    Err(format!("goldens-rebless is missing `{needle}`: {why}"))
}

fn forbid(lines: &[&str], needle: &str, why: &str) -> Result<(), String> {
    if !lines.iter().any(|line| line.contains(needle)) {
        return Ok(());
    }
    Err(format!(
        "goldens-rebless must not contain `{needle}`: {why}"
    ))
}

/// The lines of one top-level job: everything after `  <job>:` up to the next
/// two-space-indented key.
fn job_block<'a>(lines: &[&'a str], job: &str) -> Vec<&'a str> {
    let header = format!("  {job}:");
    let mut block = Vec::new();
    let mut inside = false;
    for line in lines {
        let indent = line.len() - line.trim_start().len();
        if indent == 2 && line.trim_end().ends_with(':') {
            inside = line.trim_end() == header;
            continue;
        }
        if indent == 0 && !line.trim().is_empty() {
            inside = false;
        }
        if inside {
            block.push(*line);
        }
    }
    block
}

fn count_containing(lines: &[&str], needle: &str) -> usize {
    lines.iter().filter(|line| line.contains(needle)).count()
}

#[test]
fn dispatches_with_a_pr_input_and_serializes_re_dispatches() -> Result<(), String> {
    let source = repo_file(WORKFLOW)?;
    let lines = executable_lines(&source);
    require(
        &lines,
        "workflow_dispatch:",
        "the route exists only when an actor deliberately dispatches it",
    )?;
    require(
        &lines,
        "PR_INPUT: ${{ inputs.pr }}",
        "the PR number reaches scripts through env, never interpolated into them",
    )?;
    require(
        &lines,
        "group: goldens-rebless-${{ inputs.pr || github.run_id }}",
        "one bless attempt per PR at a time",
    )?;
    require(
        &lines,
        "cancel-in-progress: true",
        "a re-dispatch supersedes; nothing durable exists until the one push",
    )
}

#[test]
fn runs_on_the_arbiter_platform_with_a_deadline() -> Result<(), String> {
    let source = repo_file(WORKFLOW)?;
    let lines = executable_lines(&source);
    require(
        &lines,
        "if: github.repository == 'EffortlessMetrics/ripr-swarm' && github.ref == 'refs/heads/main'",
        "a fork running the workflow must not touch the upstream repository, \
         and a dispatch from a non-default ref is refused (a defense-in-depth \
         guard: it cannot defend against a modified copy of the file, which is \
         why docs/CI.md names repository write access as the real boundary)",
    )?;
    require(
        &lines,
        "runs-on: ubuntu-latest",
        "Linux is the arbiter platform for goldens; a bless from another platform \
         would institutionalize the recorded Windows/CRLF drift shapes",
    )?;
    require(
        &lines,
        "timeout-minutes: 60",
        "a hung bless is a red signal with an end, not a stuck run",
    )
}

#[test]
fn checkout_uses_the_merge_ref() -> Result<(), String> {
    let source = repo_file(WORKFLOW)?;
    let lines = executable_lines(&source);
    require(
        &lines,
        "ref: refs/pull/${{ needs.prepare.outputs.pr_number }}/merge",
        "the job executes the two-parent integration tree the required \
         qualification already runs; a `refs/pull/N/head` checkout would \
         execute and bless an unmerged, unadmitted head",
    )?;
    require(
        &lines,
        "persist-credentials: false",
        "fixture runs execute PR-authored build scripts; no token may sit in \
         .git/config while they run",
    )
}

#[test]
fn preflight_refuses_forks_and_conflicts() -> Result<(), String> {
    let source = repo_file(WORKFLOW)?;
    let lines = executable_lines(&source);
    require(
        &lines,
        "^[0-9]+$",
        "the PR number is validated before it is used anywhere",
    )?;
    require(
        &lines,
        "head.repo.full_name",
        "a fork head is refused where GITHUB_TOKEN holds no write",
    )?;
    require(
        &lines,
        "mergeable",
        "the merge ref only exists while the PR merges cleanly; dispatching \
         against a missing ref must fail the preflight",
    )?;
    require(
        &lines,
        "mergeable_state",
        "the PR state is read, not assumed",
    )?;
    require(
        &lines,
        "\"dirty\"",
        "a conflicting PR is refused instead of judged against a stale merge ref",
    )
}

#[test]
fn claims_convergence_before_touching_the_pr() -> Result<(), String> {
    let source = repo_file(WORKFLOW)?;
    let lines = executable_lines(&source);
    require(
        &lines,
        "Converging this PR:",
        "the bot records its claim in the PR_AUTOMATION.md house format",
    )?;
    require(
        &lines,
        "14400",
        "another actor's convergence claim younger than 4h owns the PR; the \
         route refuses instead of racing it",
    )?;
    require(
        &lines,
        "goldens-rebless-claim",
        "the bot's own claim is marked, so a re-dispatch is not blocked by \
         itself while foreign claims still are",
    )
}

#[test]
fn fetches_the_same_locked_manifests_as_the_required_gate() -> Result<(), String> {
    let source = repo_file(WORKFLOW)?;
    let lines = executable_lines(&source);
    require(
        &lines,
        "cargo fetch --locked --manifest-path fixtures/owner_return_pin_fallible_literal/input/Cargo.toml",
        "the locked manifest the gate fetches explicitly",
    )?;
    require(
        &lines,
        "cargo fetch --locked --manifest-path fixtures/owner_return_pin_json_real_literal/input/Cargo.toml",
        "the second locked manifest the gate fetches explicitly",
    )?;
    require(
        &lines,
        "cargo fetch --locked --manifest-path crates/ripr/tests/fixtures/proptest_singleton/input/Cargo.toml",
        "a preparation gap must classify as fail, never silently bless an \
         incomplete run",
    )
}

#[test]
fn judge_refuses_semantic_and_check_json_drift() -> Result<(), String> {
    let source = repo_file(WORKFLOW)?;
    let lines = executable_lines(&source);
    require(
        &lines,
        "!= \"warn\"",
        "only drift-only status is blessable: accepting `pass` blesses nothing \
         and accepting `fail` blesses a broken run",
    )?;
    require(
        &lines,
        ".entries | length",
        "a zero-entry dispatch is a no-op, not a bless",
    )?;
    require(
        &lines,
        "select(.surface == \"check.json\")",
        "check.json drift is refused whole: the machine contract is never \
         auto-blessed, which is what keeps a partial or mixed set out",
    )?;
    require(
        &lines,
        "added_finding_ids",
        "semantic arrays gate the bless; an added finding must never be blessed",
    )?;
    require(
        &lines,
        "static_language_terms",
        "static-language boundary terms gate the bless",
    )?;
    require(
        &lines,
        "changed_stop_reasons",
        "stop-reason changes gate the bless",
    )
}

#[test]
fn judge_requires_the_byte_identity_witness() -> Result<(), String> {
    let source = repo_file(WORKFLOW)?;
    let lines = executable_lines(&source);
    require(
        &lines,
        "git diff --no-index",
        "the judge must not trust the merge-ref classifier's normalized \
         formatting-only label alone; the check.json machine contract must be \
         byte-identical before anything is blessed",
    )?;
    require(
        &lines,
        "expected/check.json",
        "the byte compare reads the committed contract side",
    )?;
    require(
        &lines,
        "target/ripr/fixtures",
        "the byte compare reads the freshly rendered actual side",
    )
}

#[test]
fn bless_reasons_derive_from_each_fixtures_own_spec() -> Result<(), String> {
    let source = repo_file(WORKFLOW)?;
    let lines = executable_lines(&source);
    require(
        &lines,
        "cargo xtask goldens bless",
        "the bless runs the real producer, whose own integrity and spec-id \
         guards still execute",
    )?;
    require(
        &lines,
        "Spec: RIPR-SPEC-",
        "each reason is derived from that fixture's SPEC.md id, so the bless \
         command's spec validation passes without inventing a reason",
    )?;
    require(
        &lines,
        "for f in $FIXTURES",
        "every judged fixture is blessed; blessing a subset would strand the \
         rest of a judged drift set as a half-blessed red PR",
    )
}

#[test]
fn confirm_requires_a_clean_second_check() -> Result<(), String> {
    let source = repo_file(WORKFLOW)?;
    let lines = executable_lines(&source);
    let checks = count_containing(&lines, "cargo xtask goldens check");
    if checks < 2 {
        return Err(format!(
            "goldens-rebless must run `cargo xtask goldens check` twice (pre-bless witness and post-bless confirmation); found {checks}"
        ));
    }
    require(
        &lines,
        "Confirm re-blessed goldens are clean",
        "the second check must actually gate the push, not merely appear",
    )?;
    require(
        &lines,
        "|| status=$?",
        "the pre-bless check's failure is captured as the witness instead of \
         aborting the job before the judge runs",
    )
}

#[test]
fn push_is_bot_authored_guarded_and_token_scoped() -> Result<(), String> {
    let source = repo_file(WORKFLOW)?;
    let lines = executable_lines(&source);
    require(
        &lines,
        "ls-remote",
        "the runbook's writer guard runs immediately before the push; a moved \
         head is reconciled, never pushed over",
    )?;
    require(
        &lines,
        "41898282+github-actions[bot]@users.noreply.github.com",
        "the bless commit is bot-attributed like the rest of the automation",
    )?;
    require(
        &lines,
        "x-access-token",
        "the push authenticates through an ephemeral token URL, not persisted \
         credentials",
    )?;
    require(
        &lines,
        "git push",
        "the one durable write of the whole route",
    )?;
    let token_steps = count_containing(&lines, "GITHUB_TOKEN: ${{ github.token }}");
    if token_steps != 1 {
        return Err(format!(
            "exactly one step (the push) may inject GITHUB_TOKEN; found {token_steps}"
        ));
    }
    let publish = job_block(&lines, "publish");
    let push_step_has_token = publish
        .iter()
        .position(|line| line.contains("id: push"))
        .is_some_and(|start| {
            publish[start..]
                .iter()
                .take_while(|line| !line.contains("- name:"))
                .any(|line| line.contains("GITHUB_TOKEN: ${{ github.token }}"))
        });
    if !push_step_has_token {
        return Err(
            "the GITHUB_TOKEN injection must sit in the publish job's `id: push` step".to_string(),
        );
    }
    Ok(())
}

#[test]
fn pr_code_and_write_token_live_in_separate_jobs() -> Result<(), String> {
    let source = repo_file(WORKFLOW)?;
    let lines = executable_lines(&source);
    let bless = job_block(&lines, "bless");
    let publish = job_block(&lines, "publish");
    if bless.is_empty() || publish.is_empty() {
        return Err("expected separate `bless` and `publish` jobs".to_string());
    }
    for line in &bless {
        if line.contains(": write") || line.contains("github.token") {
            return Err(format!(
                "the bless job runs PR-authored code and must hold no write scope or token: `{}`",
                line.trim()
            ));
        }
    }
    require(&bless, "contents: read", "the bless job is read-only")?;
    for line in &publish {
        if line.contains("cargo ") {
            return Err(format!(
                "the publish job holds the write token and must execute no PR-authored code: `{}`",
                line.trim()
            ));
        }
    }
    require(
        &publish,
        "contents: write",
        "the publish job owns the one push scope",
    )?;
    let prepare = job_block(&lines, "prepare");
    for line in &prepare {
        if line.contains("actions/checkout") || line.contains("cargo ") {
            return Err(
                "the prepare job is gh api only: no checkout and no PR-authored code".to_string(),
            );
        }
    }
    Ok(())
}

#[test]
fn publish_validates_and_commits_on_the_head() -> Result<(), String> {
    let source = repo_file(WORKFLOW)?;
    let lines = executable_lines(&source);
    let publish = job_block(&lines, "publish");
    require(
        &publish,
        "ref: ${{ needs.prepare.outputs.head_sha }}",
        "the bless commit is built on the preflight PR head, never on the merge ref",
    )?;
    require(
        &publish,
        "git rev-parse HEAD)\" = \"$HEAD_SHA\"",
        "the checked-out tree is verified to be the preflight head",
    )?;
    require(
        &publish,
        "git apply --numstat",
        "every touched path is enumerated and validated before it is applied",
    )?;
    require(
        &publish,
        "/expected/",
        "only fixture expected-files are accepted from the PR-code job",
    )?;
    require(
        &publish,
        "mode 120000",
        "symlinks in the artifact are refused",
    )?;
    require(
        &publish,
        "git apply --index",
        "the validated patch is the only change committed",
    )?;
    forbid(
        &publish,
        "git add fixtures/",
        "staging a whole directory would commit whatever PR-authored code wrote",
    )
}

#[test]
fn security_boundaries_hold_per_job() -> Result<(), String> {
    let source = repo_file(WORKFLOW)?;
    let lines = executable_lines(&source);
    let bless = job_block(&lines, "bless");
    let publish = job_block(&lines, "publish");
    let refuse = job_block(&lines, "refuse");
    let prepare = job_block(&lines, "prepare");
    require(
        &bless,
        "persist-credentials: false",
        "the job that executes PR-authored build scripts keeps no token in .git/config",
    )?;
    require(
        &publish,
        "persist-credentials: false",
        "the publish checkout never persists the write token into .git/config",
    )?;
    forbid(
        &bless,
        "GITHUB_TOKEN",
        "no token reaches the job that executes PR-authored code",
    )?;
    forbid(
        &bless,
        "rust-cache",
        "a restored cache is attacker-influenced input to the PR-code job",
    )?;
    require(
        &bless,
        "fetch-depth: 2",
        "the merge commit's parents must be present to verify its provenance",
    )?;
    require(
        &bless,
        "'HEAD^2'",
        "the merge ref's PR parent is compared with the preflight head",
    )?;
    require(
        &bless,
        "!= \"$HEAD_SHA\"",
        "a merge ref built from another head is refused",
    )?;
    for line in &refuse {
        if line.contains("contents:") && !line.contains("contents: read") {
            return Err("the refuse job comments only and must hold no contents write".to_string());
        }
    }
    require(
        &refuse,
        "pull-requests: write",
        "the refuse job posts the comment",
    )?;
    forbid(&refuse, "contents: write", "comment-only job")?;
    forbid(
        &publish,
        "refs/pull/",
        "the publish job builds on the preflight head, never the merge ref",
    )?;
    for job in [&bless, &publish, &refuse, &prepare] {
        for fragment in [
            "--force",
            "--force-with-lease",
            "+HEAD",
            "git push -f",
            " -f origin",
        ] {
            forbid(
                job,
                fragment,
                "the route never rewrites or force-pushes a branch",
            )?;
        }
    }
    require(
        &publish,
        "if [ \"$remote_head\" != \"$HEAD_SHA\" ]; then",
        "the writer guard compares the remote branch with the preflight head",
    )?;
    let guard_exit = publish
        .iter()
        .skip_while(|line| !line.contains("remote_head\" != \"$HEAD_SHA"))
        .take(3)
        .any(|line| line.trim() == "exit 1");
    if !guard_exit {
        return Err("a moved head must end the publish job with `exit 1`".to_string());
    }
    require(
        &publish,
        "^fixtures/[A-Za-z0-9_][A-Za-z0-9_-]*/expected/([A-Za-z0-9_.-]+|bless-log/[0-9a-f]{16}\\.md)$",
        "the patch path allowlist is exactly fixtures/<name>/expected/<file> or one bless-log entry (#20594)",
    )?;
    // The summary filter is anchored to git's own summary keywords: a fixture
    // named `..._renamed_...` or `..._copy_...` adds a `create mode` line for
    // its bless-log entry, which an unanchored `rename|copy` would refuse.
    require(
        &publish,
        "grep -E '^ (rename|copy) |^ mode change |mode 120000|mode 100755'",
        "the summary filter refuses renames, copies, symlinks and mode changes by git's summary keywords",
    )?;
    forbid(
        &publish,
        "grep -E 'rename|copy|",
        "an unanchored rename|copy filter refuses fixtures whose names contain those words",
    )?;
    forbid(
        &publish,
        "^.+$",
        "a widened path regex would accept any file from the PR-code job",
    )?;
    require(
        &prepare,
        "[ \"$head_protected\" != \"false\" ]",
        "a protected head branch or unreadable protection is refused before anything runs",
    )?;
    require(
        &prepare,
        "[ \"$head_branch\" = \"$default_branch\" ]",
        "the default branch is never a bless target",
    )
}

#[test]
fn re_arm_is_comment_only() -> Result<(), String> {
    let source = repo_file(WORKFLOW)?;
    let lines = executable_lines(&source);
    forbid(
        &lines,
        "labels/merge-ready",
        "GITHUB_TOKEN label edits start no workflow runs, so a label flip would \
         claim a re-arm that never happens and could strand the PR unlabeled",
    )?;
    forbid(
        &lines,
        "labels[]=merge-ready",
        "the route never adds a qualification request nobody made",
    )?;
    require(
        &lines,
        "goldens-rebless-rearm",
        "the exact re-arm command is commented on the PR after the push",
    )
}

#[test]
fn refusals_are_visible_and_push_nothing() -> Result<(), String> {
    let source = repo_file(WORKFLOW)?;
    let lines = executable_lines(&source);
    require(
        &lines,
        "goldens-rebless-refusal",
        "a refused dispatch comments the classified drift on the PR",
    )?;
    require(
        &lines,
        "steps.judge_gates.outcome",
        "the refusal comment is bound to a judged failure, not to any crash",
    )?;
    require(
        &lines,
        "needs.bless.outputs.refusal == 'true'",
        "the refuse job runs only for a judged refusal",
    )?;
    forbid(
        &lines,
        "exit 0",
        "a refused dispatch must end red; a green refusal would present the \
         no-bless as success",
    )
}

#[test]
fn workflow_stays_inside_its_write_boundary() -> Result<(), String> {
    let source = repo_file(WORKFLOW)?;
    let lines = executable_lines(&source);
    for fragment in FORBIDDEN_FRAGMENTS {
        forbid(
            &lines,
            fragment,
            "the route blesses goldens; it never gates, \
             dispatches, resolves review threads, or creates PRs",
        )?;
    }
    // Workflow-level write scopes reach every job; the one push scope lives on
    // the job only (repo-policy enforces the same rule independently).
    if lines.iter().any(|line| {
        let indent = line.len() - line.trim_start().len();
        indent == 2 && line.trim_start().ends_with(": write")
    }) {
        return Err(
            "goldens-rebless must keep write scopes on the job; a workflow-level \
             write grants them to every job"
                .to_string(),
        );
    }
    require(
        &lines,
        "contents: write",
        "the job holds exactly one push scope",
    )?;
    require(
        &lines,
        "pull-requests: write",
        "the comment authority for claim, refusal and re-arm notes",
    )
}

/// The part of a block mapping or list item indented beneath its header.
fn nested_lines<'a>(lines: &'a [&'a str], parent_indent: usize) -> &'a [&'a str] {
    let end = lines
        .iter()
        .position(|line| {
            let trimmed = line.trim_start();
            !trimmed.is_empty()
                && !trimmed.starts_with('#')
                && line.len() - trimmed.len() <= parent_indent
        })
        .unwrap_or(lines.len());
    &lines[..end]
}

/// Read an unquoted block key after its indentation has been checked.
/// A colon without a separator remains part of a plain scalar.
fn mapping_value<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let value = line.strip_prefix(key)?.strip_prefix(':')?;
    (value.is_empty() || value.starts_with([' ', '\t'])).then_some(value)
}

fn step_field<'a>(step: &[&'a str], key: &str) -> Option<(usize, &'a str)> {
    step.iter().enumerate().find_map(|(index, line)| {
        let prefix = if index == 0 { "      - " } else { "        " };
        mapping_value(line.strip_prefix(prefix)?, key).map(|value| (index, value))
    })
}

/// A deeper content line can extend a plain scalar even across a blank line.
fn inline_scalar(value: &str, following: &[&str], indent: usize) -> Option<String> {
    if nested_lines(following, indent).iter().any(|line| {
        let trimmed = line.trim_start();
        !trimmed.is_empty() && !trimmed.starts_with('#')
    }) {
        return None;
    }
    yaml_scalar(value)
}

/// Match the action and its input on the same direct item of `bless.steps`.
/// The two-space block layout keeps deeper mappings and script text out.
fn pinned_step_toolchain(steps: &[&str]) -> Option<String> {
    let reference = NO_DEFAULT_TOOLCHAIN_REFS[0];
    let action = format!("dtolnay/rust-toolchain@{reference}");
    let step = steps
        .iter()
        .enumerate()
        .filter(|(_, line)| line.starts_with("      - "))
        .map(|(index, _)| {
            let body = nested_lines(&steps[index + 1..], 6);
            &steps[index..index + 1 + body.len()]
        })
        .find(|step| {
            step_field(step, "uses")
                .and_then(|(index, value)| inline_scalar(value, &step[index + 1..], 8))
                .as_deref()
                == Some(action.as_str())
        })?;
    let (with_index, with_value) = step_field(step, "with")?;
    if !strip_trailing_comment(with_value).trim().is_empty() {
        return None;
    }
    let inputs = nested_lines(&step[with_index + 1..], 8);
    let (index, value) = inputs.iter().enumerate().find_map(|(index, line)| {
        mapping_value(line.strip_prefix("          ")?, "toolchain").map(|value| (index, value))
    })?;
    inline_scalar(value, &inputs[index + 1..], 10)
}

/// The text of a one-line YAML scalar, or `None` when the key carries no
/// usable value.
///
/// Supported shapes:
/// - a plain scalar: `1.95.0`, `stable`;
/// - a single- or double-quoted scalar: `"1.95.0"`, `'1.95.0'`;
/// - a trailing comment after any of the above: `1.95.0 # pinned`,
///   `"" # pinned`, `'' # pinned`;
/// - YAML null forms, which mean no input: empty, `~`, `null`, `Null`,
///   `NULL` (quoted or not).
///
/// A `#` inside a quoted scalar is part of the value, not a comment. This is a
/// one-line heuristic, not a full YAML parser: it does not handle multi-line
/// scalars, anchors, or escapes inside double quotes.
fn yaml_scalar(value: &str) -> Option<String> {
    let value = strip_trailing_comment(value);
    let value = strip_matching_quotes(value.trim());
    let value = value.trim();
    if value.is_empty() || is_yaml_null(value) {
        return None;
    }
    Some(value.to_string())
}

/// Drop a trailing YAML comment, respecting quoted scalars so a `#` inside
/// quotes is not treated as a comment.
fn strip_trailing_comment(value: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (index, ch) in value.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match quote {
            Some(open) => {
                if open == '"' && ch == '\\' {
                    escaped = true;
                } else if ch == open {
                    quote = None;
                }
            }
            None => {
                if ch == '"' || ch == '\'' {
                    quote = Some(ch);
                } else if ch == '#' {
                    let before = &value[..index];
                    if before.is_empty() || before.chars().last().is_some_and(char::is_whitespace) {
                        return before;
                    }
                }
            }
        }
    }
    value
}

/// Strip one pair of matching single or double quotes, if present.
fn strip_matching_quotes(value: &str) -> &str {
    for quote in ['"', '\''] {
        if value.len() >= 2 && value.starts_with(quote) && value.ends_with(quote) {
            return &value[1..value.len() - 1];
        }
    }
    value
}

/// YAML null spellings that mean the key carries no value.
fn is_yaml_null(value: &str) -> bool {
    matches!(value, "~" | "null" | "Null" | "NULL")
}

#[test]
fn bless_installs_the_pinned_toolchain() -> Result<(), String> {
    let source = repo_file(WORKFLOW)?;
    let lines = executable_lines(&source);
    let bless = job_block(&lines, "bless");
    let steps_index = bless
        .iter()
        .position(|line| {
            line.strip_prefix("    ")
                .and_then(|line| mapping_value(line, "steps"))
                .is_some_and(|value| strip_trailing_comment(value).trim().is_empty())
        })
        .ok_or_else(|| "the bless job must define its steps".to_string())?;
    let steps = nested_lines(&bless[steps_index + 1..], 4);
    let value = pinned_step_toolchain(steps).ok_or_else(|| {
        "the bless job must install the pinned action with an explicit `with: toolchain:` input (#14563)"
            .to_string()
    })?;
    if value != "1.100.0" {
        return Err(format!(
            "the bless toolchain must be 1.100.0 to match rust-toolchain.toml; found `{value}`"
        ));
    }
    Ok(())
}

fn step_value(source: &str) -> Option<String> {
    pinned_step_toolchain(&source.lines().collect::<Vec<_>>())
}

#[test]
fn toolchain_scalar_shapes() -> Result<(), String> {
    let reference = NO_DEFAULT_TOOLCHAIN_REFS[0];
    let cases = [
        ("plain", "1.95.0", true),
        ("double quoted", "\"1.95.0\"", true),
        ("single quoted", "'1.95.0'", true),
        ("plain with comment", "1.95.0 # pinned", true),
        ("double quoted with comment", "\"1.95.0\" # pinned", true),
        ("single quoted with comment", "'1.95.0' # pinned", true),
        ("hash inside quotes", "\"a#b\"", true),
        ("empty", "", false),
        ("double quoted empty", "\"\"", false),
        ("single quoted empty", "''", false),
        ("double quoted empty with comment", "\"\" # pinned", false),
        ("single quoted empty with comment", "'' # pinned", false),
        ("whitespace only", "   ", false),
        ("double quoted whitespace", "\"   \"", false),
        ("comment only", "# pinned", false),
        ("tilde null", "~", false),
        ("null", "null", false),
        ("Null", "Null", false),
        ("NULL", "NULL", false),
        ("quoted null", "\"null\"", false),
    ];
    for (name, value, expected) in cases {
        let source = format!(
            "      - name: Install\n        uses: dtolnay/rust-toolchain@{reference}\n        with:\n          toolchain: {value}\n"
        );
        let accepted = step_value(&source).is_some();
        if accepted != expected {
            return Err(format!(
                "{name}: expected accepted={expected}, got accepted={accepted}"
            ));
        }
    }
    Ok(())
}

#[test]
fn toolchain_parser_shapes() -> Result<(), String> {
    let reference = NO_DEFAULT_TOOLCHAIN_REFS[0];
    let cases = [
        (
            "block scalar under with:",
            format!(
                "      - name: Install\n        uses: dtolnay/rust-toolchain@{reference}\n        with:\n          components: |\n            toolchain: 1.95.0\n"
            ),
            None,
        ),
        (
            "nested mapping under with:",
            format!(
                "      - name: Install\n        uses: dtolnay/rust-toolchain@{reference}\n        with:\n          components:\n            toolchain: 1.95.0\n"
            ),
            None,
        ),
        (
            "blank line between uses and with",
            format!(
                "      - name: Install\n        uses: dtolnay/rust-toolchain@{reference}\n\n        with:\n          toolchain: 1.95.0\n"
            ),
            Some("1.95.0"),
        ),
        (
            "blank line inside with",
            format!(
                "      - uses: dtolnay/rust-toolchain@{reference}\n        with: # input\n\n          toolchain: 1.95.0\n"
            ),
            Some("1.95.0"),
        ),
        (
            "missing key separator",
            format!(
                "      - uses: dtolnay/rust-toolchain@{reference}\n        with:\n          toolchain:1.95.0\n"
            ),
            None,
        ),
        (
            "action text in name",
            format!(
                "      - name: Example uses: dtolnay/rust-toolchain@{reference}\n        uses: actions/checkout@v4\n        with:\n          toolchain: 1.95.0\n"
            ),
            None,
        ),
        (
            "action and input text in run",
            format!(
                "      - run: |\n          - uses: dtolnay/rust-toolchain@{reference}\n            with:\n              toolchain: 1.95.0\n"
            ),
            None,
        ),
        (
            "action text in run before real step",
            format!(
                "      - run: |\n          uses: dtolnay/rust-toolchain@{reference}\n      - uses: dtolnay/rust-toolchain@{reference}\n        with:\n          toolchain: 1.95.0\n"
            ),
            Some("1.95.0"),
        ),
        (
            "input is on sibling step",
            format!(
                "      - uses: dtolnay/rust-toolchain@{reference}\n\n      - uses: dtolnay/rust-toolchain@stable\n        with:\n          toolchain: 1.95.0\n"
            ),
            None,
        ),
        (
            "continued action ref",
            format!(
                "      - uses: dtolnay/rust-toolchain@{reference}\n\n          extra\n        with:\n          toolchain: 1.95.0\n"
            ),
            None,
        ),
        (
            "continued toolchain value",
            format!(
                "      - uses: dtolnay/rust-toolchain@{reference}\n        with:\n          toolchain: 1.95.0\n\n            extra\n"
            ),
            None,
        ),
        (
            "different action ref",
            format!(
                "      - uses: dtolnay/rust-toolchain@{reference}-extra\n        with:\n          toolchain: 1.95.0\n"
            ),
            None,
        ),
        (
            "with before a quoted action",
            format!(
                "      - with:\n          toolchain: '1.95.0' # pinned\n        uses: \"dtolnay/rust-toolchain@{reference}\" # v1\n"
            ),
            Some("1.95.0"),
        ),
        (
            "direct child",
            format!(
                "      - name: Install\n        uses: dtolnay/rust-toolchain@{reference}\n        with:\n          toolchain: 1.95.0\n"
            ),
            Some("1.95.0"),
        ),
        (
            "env: toolchain",
            format!(
                "      - name: Install\n        uses: dtolnay/rust-toolchain@{reference}\n        env:\n          toolchain: 1.95.0\n"
            ),
            None,
        ),
    ];
    for (name, source, expected) in cases {
        let actual = step_value(&source);
        if actual.as_deref() != expected {
            return Err(format!("{name}: expected {expected:?}, got {actual:?}"));
        }
    }
    Ok(())
}

#[test]
fn run_block_budget_is_registered() -> Result<(), String> {
    let allowlist = repo_file(ALLOWLIST)?;
    if allowlist
        .lines()
        .any(|line| line.starts_with(".github/workflows/goldens-rebless.yml|"))
    {
        return Ok(());
    }
    Err(
        "check-workflows requires a run-block budget row for every workflow; \
         the goldens-rebless row in policy/workflow_allowlist.txt is part of \
         its contract"
            .to_string(),
    )
}
