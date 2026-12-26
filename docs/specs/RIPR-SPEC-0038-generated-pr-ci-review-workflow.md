# RIPR-SPEC-0038: Generated PR CI Review Workflow

Status: proposed

Owner: ripr maintainers

Lane: 4

Linked proposal:
[RIPR-PROP-0004: PR / CI Review Cockpit](../proposals/RIPR-PROP-0004-pr-ci-review-cockpit.md)

Linked plan:
[Lane 4 implementation plan](../../plans/lane4-pr-ci-review-cockpit/implementation-plan.md)

## Problem

Generated GitHub CI is the surface most reviewers see first. RIPR already
produces a PR review front panel, a report packet index, advisory summaries,
gate decisions, receipts, calibration context, and language-preview evidence.
Without an explicit generated-workflow contract, those surfaces can drift into
a file pile, duplicate authority, or hide missing artifacts.

Lane 4 needs generated CI to compose explicit artifacts into a reviewer-first
story while preserving the boundary that summaries and indexes are advisory
projections. Gate decisions, when configured, remain the pass/fail authority.

## Behavior

The generated PR CI workflow must be cheap, installable, predictable, and
advisory by default. Its header must give the public CI guide URL rather than
requiring `docs/CI.md` in the adopter's repository. The repository-variable
comments must name GitHub's `Settings > Secrets and variables > Actions >
Variables` location directly above `RIPR_GATE_MODE`.

Its canonical shape is:

```text
checkout and setup
-> install or run ripr
-> run public advisory report commands
-> render front panel and packet index when inputs exist
-> append a compact reviewer-first job summary
-> upload the complete report packet
-> preserve configured gate-decision authority
```

The job summary keeps each section's at-a-glance lines and names its full
Markdown report by its path inside the `ripr-reports` artifact (for example
`ripr/pilot/pilot-summary.md`) instead of inlining it (#14301). Only the
inline comment publish plan stays inline, in one collapsed block. The
`ci_summary` test `complete_artifacts_render_every_section_in_order` (the
single fold) and `generated_workflow_replay_prints_only_runnable_next_steps`
(no inlined report heading, under 20,000 bytes) pin this.

The workflow may summarize and upload evidence. It must not create analyzer
truth, rerun hidden analysis to patch missing artifacts, edit source, generate
tests, call providers, run mutation testing, publish inline comments, change
branch protection, or change default CI blocking.

The `Install ripr` step runs the `.github/actions/ripr-check` composite Action
from the pinned release's tag (`EffortlessMetrics/ripr/.github/actions/ripr-check@v<version>`,
`version: <version>`, `install-only: true`), so the generated workflow carries
no installer shell of its own (#5409). The Action's `Install ripr` block (shell
`bash`) installs the exact pinned release's prebuilt archive for the runner (#6245). Linux and
macOS x64/ARM64 take the `tar.gz`; Windows x64 (`x86_64-pc-windows-msvc`) takes
the `zip` containing `ripr.exe`. Targets, archive kinds and executable names
come from `policy/distribution.toml`, bound by drift tests. The step:

- verifies the published SHA-256 before extraction and extracts into
  `$RUNNER_TEMP/ripr-bin`, then runs the selected executable by absolute path
  and requires it to report the pinned version;
- extracts the Windows zip with the `tar.exe` (bsdtar) that Windows ships,
  addressed under `%SystemRoot%\System32` so Git for Windows' GNU `tar`, which
  cannot read zip, and anything on `PATH` cannot stand in, and refuses any
  entry that is not a flat root name (nested, absolute, drive-letter,
  backslash, `..`) or is duplicated;
- reaches `cargo install` only for a genuinely unmapped runner or an archive
  that cannot be downloaded; a missing checksum, checksum mismatch, bad
  archive, wrong payload or wrong reported version exits 1 with no fallback;
- stops with an explicit unsupported error on Windows ARM64.

`tests/ripr_check_action.rs` and the archive replays in
`tests/generated_review_workflow/main.rs` run that block with the version the
generated workflow passes. A ripr already on `PATH` is reused only when it
reports exactly the pinned version.

Its `Pick the ripr check base` step (#14800, #15399) chooses the base and
the one remote ref that holds it, then the `Run ripr check` step runs with it:

- with no explicit `base`: on `pull_request`, the base branch; on `push` to the
  default branch with a usable `github.event.before`, the commit before the
  push; otherwise the default branch by name (`origin/<default branch>`),
  including a manual, scheduled or first-push run on it, which is then an empty
  diff whatever the branch is called (#20395). On the default branch a
  `ripr.toml` that sets `analysis.base_ref` leaves the base to ripr instead,
  unless `fetch-base` is on. Where the event names no default branch, ripr's
  own detection;
- an explicit `origin/<branch>`, bare branch name or full commit SHA is fetched
  the same way (`refs/heads/<branch>` counts as the bare name, #20408); a
  bare name with no remote branch reaches ripr unchanged; a
  `base` starting with `-` or spanning lines is refused with exit 2 before git
  or ripr runs;
- fetches that ref and, only in a shallow checkout, deepens both sides in
  doubling steps (50 to 1,600 commits, then `--unshallow`) until HEAD has a
  merge base with it; a full checkout runs no `--depth` or `--deepen`, and a
  failed fetch warns and leaves the repair message to `ripr check`;
- restores ripr's analysis cache under `runner.temp` (`RIPR_CACHE_DIR`) with a
  commit-pinned `actions/cache/restore` when the `cache` input is `true`
  (default), and after a completed check saves it with `actions/cache/save`
  only when the check wrote a cache file and the restore was not an exact hit;
- writes the report to a fresh per-invocation file (output `report`) and the job
  log, a text report also to the job summary (a `json` or `sarif` report
  instead gets one summary line stating its analysis outcome and the number
  of findings the analysis recorded; an incomplete analysis or a run that
  checked no changed behavior is marked as not a clean result, with a warning
  annotation for an incomplete analysis and for `no_scope`), and the exit
  status to output
  `exit-code`; `ripr check` exit codes are unchanged, so findings stay advisory;
- on a nonzero exit, fails the step with one escaped `::error` annotation that
  names the exit meaning and up to eight of ripr's reason lines, with
  `RIPR_QUIET` set and `ripr progress:` lines dropped so a configuration
  error keeps its fix hint;
- replays report and stderr text inside a `::stop-commands::` window, each
  marker on its own line, so quoted text cannot issue workflow commands; only
  the `format: github` report is emitted before the window.

The generated workflow must keep Rust-default behavior unchanged unless a later
spec explicitly changes that default. Language-aware grouping is opt-in and
appears only when configured language metadata includes more than Rust.

## Required Evidence

A generated workflow run should make these evidence boundaries visible:

- the public commands used to generate advisory PR-time artifacts;
- the path to the PR review front panel when present;
- the path to the report packet index when present;
- the uploaded report packet name and included directories;
- warnings for missing expected artifacts and known regeneration commands;
- the configured gate-decision artifact when present;
- advisory text explaining that the job summary, front panel, and packet index
  are not gate authority;
- preview-language labels when TypeScript, JavaScript, Python, or later preview
  adapters contribute grouped evidence;
- preview-language actionability state/category counts, repair-packet-ready
  counts, static-limit context, and explicit no-gate-impact summary fields when
  those fields are present in artifacts;
- receipts or movement reports when supplied by existing artifacts.

Missing optional inputs remain warnings or missing-artifact entries. Missing
optional inputs must not fail generated CI unless an explicit gate decision
already reports `blocked` or `config_error`.

## Inputs

The generated workflow may consume only explicit repository and RIPR artifact
inputs:

| Input | Purpose |
| --- | --- |
| `ripr.toml` | Public configuration, including optional language settings. |
| `target/ripr/reports/**` | Report JSON, Markdown, calibration, gate, receipt, and index artifacts. |
| `target/ripr/review/**` | PR guidance and review-comment artifacts. |
| `target/ripr/workflow/**` | Agent and repair workflow evidence. |
| `target/ripr/agent/**` | Agent handoff packets when generated. |
| `target/ripr/receipts/**` | Repair and validation receipts. |
| `target/ci/**` | CI-local outputs and summaries. |

Generated CI must not inspect source to infer missing report fields, call
external providers for missing evidence, or depend on unpublished `xtask`
commands when a public `ripr` command is the intended installed surface.

## Outputs

The generated workflow should produce or upload:

- `target/ripr/reports/pr-review-front-panel.{json,md}` when its explicit
  inputs are available;
- `target/ripr/reports/index.{json,md}` when report packet inputs are
  available;
- lower-level report artifacts used by those projections;
- a GitHub job summary with reviewer-first sections;
- an uploaded `ripr-reports` artifact packet.

The job summary should prefer reviewer questions over schema topology:

```text
Start here
Top issue or fallback state
Policy and gate authority
Repair or regeneration command
Receipt and movement state
Uploaded artifacts
Advisory limits
```

When an expected artifact is missing, the summary or packet index should show
the missing artifact and the regeneration command when known. If no command is
known, the missing entry must say so explicitly.

Commands and paths the summary shows from the packets (front panel, first
action, start-here and the first-action fallback) name the repository root
(`.`) wherever a packet wrote the runner's checkout path, so they paste into a
reader's own checkout. That covers the producer's display spelling of the
root (forward slashes on Windows) and its shell-quoted form: a checkout whose
path holds an apostrophe or a space is shown as `'.'` inside its quotes. The
uploaded artifact and the step log keep the real path.

When the pull request analysis did not run, the visible first-run status says
why instead of leaving the reason in the uploaded start-here report:

- a blocked start-here packet's own reason is shown with its selected state;
- a run whose event is not `pull_request` states that it has no pull request
  before the states that follow from that, and names opening or updating a
  pull request as the next step. A `pull_request` event and an unset event add
  nothing.

## Generated Workflow Sections

The generated workflow should keep these sections stable enough for tests and
reviewers:

1. setup and tool availability;
2. advisory RIPR report generation;
3. optional gate evaluation when configured;
4. PR review front panel rendering;
5. report packet index rendering;
6. job-summary append;
7. artifact upload.

Gate evaluation may set pass/fail according to its own configured policy. The
front panel, packet index, and job summary may point to that decision, but they
do not become authority.

When the configured gate fails the job, the failing step's error annotation and
the job summary's first block restate that decision so the author does not
have to open a log group or scroll to find it:

- a `blocked` decision: the mode, the number of blocking gaps or blocking
  exception-policy violations, and the first blocking reason;
- a `config_error` decision: the gate's own configuration error;
- a set `RIPR_GATE_MODE` the gate does not accept: the gate's own refusal and
  where the variable is edited. The gate is not run under such a value.

The restatement is read from the decision report the gate wrote and is used
only when that report names the mode the run is set to. A report from another
mode, an unreadable report, and a decision that does not fail add nothing. The
annotation falls back to the gate command line and exit code when the report
does not state the status that exit code means. This is presentation only: it
never changes the decision or the exit code.

The pull request summary comment (`ripr pr-comments summary`) states the same
verdict first, read the same way, and is posted for it even when there are no
finding rows. Text from the analyzed change in that statement is rendered
inert, like the rest of the comment. The comment calls itself advisory and
says it does not block merging only when the job cannot fail on the gate: an
empty `RIPR_GATE_MODE` or `visible-only`, the values the workflow marks
`continue-on-error`. Any other value is named in the footer as a check that can
block merging.

## Language-Aware Grouping

Rust-only generated CI output remains the default. For a configuration that
declares only Rust, generated workflow output must remain unchanged except for
explicitly accepted wording improvements.

When configuration declares additional preview languages:

- findings and advisory summaries may be grouped by language;
- preview languages must be labeled `preview` and advisory;
- TypeScript-family output must keep separately labeled JavaScript preview
  evidence in a `javascript` group when TypeScript preview is configured;
- preview groups should summarize actionability state/category counts,
  repair-packet-ready counts, static-limit context, and an explicit
  `gate_impact = none` boundary where the generated workflow can derive those
  values from existing artifacts;
- preview groups must not be promoted to gate eligibility by the workflow;
- missing preview evidence must be shown as missing, disabled, or unsupported
  rather than hidden;
- gate authority remains unchanged.

Language grouping is a presentation and routing feature. It does not change
analysis, recommendation ranking, editor behavior, or policy semantics.

## Repair And Regeneration Commands

Generated CI should prefer copyable commands that use public `ripr` surfaces:

- regenerate the PR review front panel;
- regenerate the report packet index;
- run or refresh PR guidance;
- run gate evaluation when configured;
- run agent verification when a receipt path is available.

Commands must be bounded to explicit inputs and outputs. They must not imply
that generated CI can create tests, edit source, or run provider-backed repair.

## Non-Goals

- No analyzer behavior changes.
- No recommendation ranking changes.
- No report producer implementation in this spec PR.
- No hidden artifact discovery.
- No hidden analysis reruns.
- No generated tests.
- No source edits.
- No provider or API calls.
- No mutation execution.
- No LSP or editor behavior changes.
- No inline comment publishing.
- No branch-protection changes.
- No default CI blocking changes.
- No gate policy semantic changes.
- No runtime correctness or complete-test-suite claims.

## Acceptance Examples

- Rust-default generated CI runs the existing advisory workflow and produces
  the same required job outcomes as before.
- A complete report packet appends a summary that points first to
  `pr-review-front-panel.md` and `index.md`.
- A missing front panel leaves lower-level artifacts visible and shows the
  front-panel regeneration command when the command is known.
- A missing optional calibration report is a warning, not a workflow failure.
- A non-regular file or a file over 256 MiB at `GITHUB_EVENT_PATH` makes
  `ripr reports ci-packet` exit `2` before any step runs. A missing file or
  malformed event JSON remains advisory during label capture (#19236).
- A configured blocked gate points to `gate-decision.md` as authority and does
  not treat the job summary as the gate.
- A configured blocked gate makes `ripr reports ci-packet` exit `3` (the gate's
  decision exit) when no other required step failed; any other required
  failure exits `2`, even when the gate also blocked (docs/EXIT_CODES.md).
- A pull request file named `a<newline>::error::forged` appears in a
  `ripr reports ci-packet` child report inside a `::stop-commands::` window, so
  the runner reads no workflow command from it; child stderr is replayed in
  the same window on the packet's stdout (#15918).
- A TypeScript preview packet groups advisory evidence under a preview label,
  includes separately labeled JavaScript preview evidence when present, reports
  actionability and repair-packet-ready counts, and keeps gate impact at none.
- A Python preview packet with parse scaffold but no findings reports preview
  availability without inventing findings.
- A generated workflow never auto-refreshes baselines, branch protection, or
  gate defaults.

## Test Mapping

The event input tests in `crates/ripr/tests/cli_smoke/implicit_inputs.rs`
cover refusal before output (`ci_packet_refuses_unsafe_events_before_starting_a_step`)
and label capture (`ci_packet_keeps_regular_event_labels_and_advisory_diagnostics`).

Existing generated-workflow tests cover advisory defaults, artifact upload, and
non-blocking workflow generation:

- `crates/ripr/src/cli/commands/tests.rs::init_generated_github_workflow_is_advisory`.
- `crates/ripr/src/cli/commands/tests.rs::init_generated_github_workflow_never_auto_refreshes_baseline`.
- `crates/ripr/src/cli/commands/tests.rs::init_generated_github_workflow_uploads_reports_and_makes_sarif_optional`.
- `crates/ripr/src/cli/commands/tests.rs::init_generated_github_workflow_matches_smoke_fixture`.
- `crates/ripr/tests/cli_smoke.rs::init_ci_github_dry_run_prints_config_and_workflow_without_writing`.
- `crates/ripr/tests/cli_smoke.rs::init_ci_github_writes_non_blocking_report_workflow`.

Additional workflow controls cover regeneration commands, preview grouping
and the summary entry point.

- `crates/ripr/src/cli/commands/tests.rs::init_generated_github_workflow_names_cockpit_repair_commands`
- `crates/ripr/src/cli/commands/tests.rs::init_generated_github_workflow_groups_preview_languages_only_when_configured`
- `crates/ripr/src/cli/commands/tests.rs::init_generated_github_workflow_renders_the_summary_with_one_command`

Review the generated artifacts for the following behavior.

- front-panel and packet-index summary placement.
- missing-artifact warnings and regeneration commands.
- gate-decision authority text.
- Rust-only output staying unchanged.
- configured preview-language grouping, including TypeScript-family JavaScript
  grouping and actionability/gate-impact fields.

## Implementation Mapping

Three files own the workflow and its verification.

- `crates/ripr/src/cli/commands/init_workflow.rs` generates GitHub workflow YAML.
- `crates/ripr/tests/cli_smoke.rs` exercises public `ripr init --ci github`
  behavior.
- `docs/PR_AUTOMATION.md` documents shape/check/report packet automation.

Follow-up Lane 4 implementation should:

- audit current generated workflow behavior against this spec.
- add or adjust generated summary text only where it improves cockpit
  readability without changing gate defaults.
- wire language-aware grouping only after preview-language evidence is ready
  and explicitly configured.
- add dogfood receipts for missing-proof, blocked-gate, improved, unchanged,
  and preview-language packet cases.

## Metrics

Future metrics may count:

- `generated_pr_ci_workflows`;
- `generated_pr_ci_front_panel_present`;
- `generated_pr_ci_packet_index_present`;
- `generated_pr_ci_missing_expected_artifacts`;
- `generated_pr_ci_regeneration_commands`;
- `generated_pr_ci_gate_authority_links`;
- `generated_pr_ci_language_groups`;
- `generated_pr_ci_preview_language_groups`;
- `generated_pr_ci_preview_language_javascript_group`;
- `generated_pr_ci_preview_actionability_groups`;
- `generated_pr_ci_preview_gate_impact_none`;
- `generated_pr_ci_rust_default_unchanged`;
- `generated_pr_ci_advisory_summaries`.

## Validation

The spec PR should run:

```bash
cargo xtask check-spec-format
cargo xtask check-doc-index
cargo xtask markdown-links
cargo xtask check-static-language
cargo xtask check-traceability
cargo xtask check-pr
git diff --check
```
