/// The default first screen: `ripr`, `ripr --help`, `ripr -h`, `ripr help`.
///
/// This answers "what are you trying to do?" before "what commands exist?"
/// (#1613). The previous overview opened with every policy, ledger, badge, and
/// calibration command — 91 lines, with the quick start buried at line 75 — so
/// a first-time reader had to scroll past the operator surface to find
/// `doctor`. The exhaustive inventory now lives in [`HELP_ALL`] behind
/// `ripr help --all`, and per-command flags behind `ripr help <command>`.
///
/// `help_overview_fits_one_screen` pins the envelope so this cannot silently
/// grow back into a dump.
///
/// The first line is not free prose: "changed code where the nearby tests may
/// not actually catch the behavior" is the canonical description of what
/// `ripr` looks for, listed as such in `docs/TERMINOLOGY.md`. Reword it there
/// first, everywhere, or not at all — `help_runs` in `tests/cli_smoke.rs`
/// holds this line to that vocabulary. The language note stops Python and
/// TypeScript users from concluding ripr does not apply to them.
pub(super) const HELP: &str = r#"ripr — find changed code where nearby tests may not actually catch the
       changed behavior (Rust; Python and TypeScript in preview).

Usage:
  ripr <command> [options]

Try this first:
  ripr check                      Analyze the current diff, name the top gap.

Uses tracked edits, or committed history when clean. On a clean base branch,
edit a tracked source file first; new files need git add -N PATH.

The loop is: ripr names one gap -> you add one focused test -> ripr records
whether the gap closed. `ripr check` reads uncommitted edits; `ripr repair`
needs your source change committed so it can tell your new test apart from it.
`ripr.toml` is optional; the zero-config run is the intended first interface.

What are you trying to do?
  Diagnose setup        ripr doctor
  Inspect one change    ripr check [--base REV | --diff PATH]
                                   [--format human-full | json]
  Guided repo adoption  ripr pilot --root .
  Understand a finding  ripr explain <finding-id>
                        ripr context --at <finding-id>
  Repair a Rust gap     ripr repair [<item>]
                        # edit one focused test
                        ripr continue
  Repair a diff gap     follow the start from ripr check, when offered
  Compose PR evidence   ripr first-pr --root . --base BASE --head HEAD
  Work in an editor     ripr lsp --stdio (started by your editor)
  Adopt advisory CI     ripr init --ci github
  Wire up your agent    ripr init --agents all

More:
  ripr help <command>    Options for one command.
  ripr help --all        Every command, grouped by area.
  ripr help --json       Versioned machine-readable command catalog.

Exit codes: 0 completed, 2 could not complete (usage, configuration, or
operational error), 3 ripr declined: a blocking result, or a request it will
not run (the output says why), 130 interrupted standalone check.
Full contract: https://github.com/EffortlessMetrics/ripr/blob/main/docs/EXIT_CODES.md
Global flags: -v, --verbose   Extra pipeline diagnostics on stderr: timings and
verdict reasons (any position but `help --json`). RIPR_VERBOSE=1 is stderr-only.

ripr reads your changed code, imagines small bugs in it, and checks whether
your tests would likely catch them. It does not run mutants or your tests and
reports no runtime outcomes; a real mutation runner confirms later.
"#;

/// The exhaustive command reference: `ripr help --all`.
///
/// Every command the parser accepts must appear here. `help_all_documents_every_
/// public_command` enforces that against the parser's own list, because the
/// previous overview had already drifted behind it — `pr-summary`,
/// `annotations`, `pr-evidence`, and `impacted-evidence` were all reachable and
/// undocumented.
pub(super) const HELP_ALL: &str = r#"ripr — complete command reference.

Task-oriented overview: ripr --help
Options for one command: ripr help <command>
Machine catalog: ripr help --json  (this route accepts no other arguments)

Global flags (accepted in any position, before or after the command, except on ripr help --json):
  -v, --verbose   Extra pipeline diagnostics on stderr: analyzed languages,
                  mode, scope, change-point/finding counts, per-phase timings,
                  and one verdict line per finding naming its stage states and
                  the first stage that is not yes; ripr pilot also prints a
                  per-stage timing table after a complete run. A -v/--verbose
                  token is always this global flag, never another flag's
                  value. RIPR_VERBOSE=1 turns on the stderr diagnostics only,
                  without editing argv and without changing stdout (unset,
                  empty, 0 or false leave it off).

Flag values: `--name value` and `--name=value` are the same on every command;
tokens after a literal `--` are left as written. Switches take no value, so
`--quiet=false` is refused: leave the switch out instead.

Task map:
  Diagnose setup        ripr doctor
  Inspect one change    ripr check
  Guided repo adoption  ripr pilot --root .
  Repair a Rust gap     ripr repair [<item>] | ripr continue | ripr status
  Repair a diff gap     follow the start from ripr check, when offered
  Compose PR evidence   ripr first-pr --root . --base BASE --head HEAD
  Adopt advisory CI     ripr init --ci github
  Wire up your agent    ripr init --agents claude|codex|cursor|all

Setup:
  ripr doctor
  ripr capabilities [--language NAME] [--json | --markdown]
  ripr completions <bash|zsh|fish|powershell>
  ripr init [--root PATH] [--ci github|gitlab] [--mcp] [--agents TARGET] [--dry-run] [--force]
  ripr config validate [--root PATH]
  ripr cache status [--root PATH] [--json]
  ripr cache export [--root PATH] --out NEW_DIRECTORY
  ripr cache clear [--root PATH] [--dry-run] [--force]

Analysis:
  ripr pilot [--root PATH] [--out PATH] [--mode draft] [--max-seams 5] [--timeout-ms 30000] [--format json]
  ripr check [--base REV] [--worktree] [--diff PATH] [--mode draft] [--format FORMAT]
  ripr diff [--root .] [--base REV] [--head HEAD] [--mode draft] [--json]
  ripr explain [--base REV] [--worktree|--committed|--diff PATH] <finding-id|file:line>
  ripr context [--base REV] [--worktree|--committed|--diff PATH] --at <finding-id|file:line>
  ripr rerun --changed-test PATH[::TEST_NODE] [--root PATH] [--json] [--out PATH]
  ripr rerun --gap CANONICAL_GAP_ID --gap-ledger PATH [--root PATH] [--json] [--out PATH]
  ripr evidence-health [--root PATH] [--out PATH] [--out-md PATH] [--mutation-calibration PATH]
  ripr calibrate cargo-mutants --mutants-json PATH --repo-exposure-json PATH [--format md|markdown|text|json] [--out PATH]

Repair:
  ripr repair [<item>] [--root PATH] [--base REF] [--json]
  ripr continue [--attempt ID] [--root PATH] [--json]
  ripr status [--attempt ID] [--root PATH] [--json]

Editor & Agent:
  ripr lsp [--stdio]
  ripr mcp [--stdio] [--root PATH]
  ripr agent repair --root . --seam-id ID --phase before   [advanced]
  ripr agent repair --root . (--attempt ID | --seam-id ID) --phase after   [advanced]
  ripr agent repair --root . --attempt ID --phase verify --verify-authorized --verify-authority ID   [advanced]
  ripr agent start --root . --seam-id ID [--out target/ripr/workflow]   [advanced]
  ripr agent brief --root . (--diff PATH|--base REV|--files PATHS|--seam-id ID) --json   [advanced]
  ripr agent packet --root . (--seam-id ID | --gap-ledger PATH --gap-id ID) --json   [advanced]
  ripr agent card --root . --seam-id ID [--json]   [advanced]
  ripr agent stub --root . (--seam-id ID | --at FILE:LINE [--kind FAMILY]) [--write] [--json]   [advanced]
  ripr agent verify --root . --before before.json --after after.json --json   [advanced]
  ripr agent verify-execute --root . --packet packet.json --result-json result.json --authorize --json   [advanced]
  ripr agent receipt --root . --verify-json agent-verify.json --seam-id ID --json   [advanced]
  ripr agent status --root . [--json]   [advanced]
  ripr agent review-summary --root . [--json]   [advanced]
  ripr swarm queue [--root .] [--gap-ledger target/ripr/reports/gap-decision-ledger.json] [--language NAME] [--top 10]
  ripr swarm ingest [--root .] --result target/ripr/workflow/agent-result.json
  ripr plus (--repo-exposure-summary target/ripr/reports/repo-exposure-summary.json|--gap-ledger target/ripr/reports/gap-decision-ledger.json) [--root PATH] [--check]

PR & Review:
  ripr outcome --before PATH --after PATH [--format md|markdown|text|json] [--out PATH]
  ripr first-pr [--root .] [--base REV] [--head HEAD] [--gap-ledger target/ripr/reports/gap-decision-ledger.json] [--output-dir target/ripr/reports] [--check|--run-chain]
  ripr start-here [same options as first-pr]   [compatibility]
  ripr first-action [--root .] (--pr-guidance target/ripr/review/comments.json|--assistant-proof target/ripr/reports/test-oracle-assistant-proof.json|--gap-ledger target/ripr/reports/gap-decision-ledger.json|--ledger target/ripr/reports/pr-evidence-ledger.json) [--out target/ripr/reports/first-useful-action.json]
  ripr review-comments --root . --base SHA --head SHA [--out target/ripr/review/comments.json]
  ripr pr-summary [--check] [--baseline <before.json>]
  ripr pr-evidence [--base <rev>] [--head <rev>] [--root <path>] [--check]
  ripr impacted-evidence [--pr-evidence <path>] [--label <label>] [--labels <csv>] [--check]
  ripr annotations [--comments <path>] [--out <path>] [--check]
  ripr pr-ledger record --pr-number 123 --base SHA --head SHA (--gate target/ripr/reports/gate-decision.json|--baseline-delta target/ripr/reports/baseline-debt-delta.json|--zero-status target/ripr/reports/ripr-zero-status.json|--pr-guidance target/ripr/review/comments.json|--gap-ledger target/ripr/reports/gap-decision-ledger.json) [--root PATH] [--out target/ripr/reports/pr-evidence-ledger.json] [--out-jsonl .ripr/pr-evidence-ledger.jsonl]
  ripr pr-comments existing [--root .] [--raw target/ripr/review/existing-comments.raw.json|-] [--out target/ripr/review/existing-comments.json]
  ripr pr-comments plan --pr-guidance target/ripr/review/comments.json [--existing-comments target/ripr/review/existing-comments.json] [--mode off|plan|inline] [--out target/ripr/review/comment-publish-plan.json]
  ripr pr-comments requests --pull-request N --head-sha SHA [--root .] [--plan target/ripr/review/comment-publish-plan.json] [--output-dir target/ripr/review/publish]
  ripr pr-comments summary --pull-request N --head-sha SHA [--root .] [--pr-guidance target/ripr/review/comments.json] [--raw PATH|-] [--run-url URL] [--output-dir target/ripr/review/summary]
  ripr pr-review front-panel (--pr-guidance target/ripr/review/comments.json|--first-action target/ripr/reports/first-useful-action.json|--assistant-proof target/ripr/reports/test-oracle-assistant-proof.json|--assistant-health target/ripr/reports/assistant-loop-health.json|--ledger target/ripr/reports/pr-evidence-ledger.json) [--out target/ripr/reports/pr-review-front-panel.json]
  ripr coverage-grip frontier (--ledger target/ripr/reports/pr-evidence-ledger.json|--baseline-delta target/ripr/reports/baseline-debt-delta.json|--zero-status target/ripr/reports/ripr-zero-status.json) [--coverage target/ripr/reports/coverage-summary.json] [--out target/ripr/reports/coverage-grip-frontier.json]
  ripr assistant-loop proof --pr-guidance target/ripr/review/comments.json --agent-packet target/ripr/workflow/agent-brief.json --before target/ripr/pilot/repo-exposure.json --after target/ripr/pilot/after.repo-exposure.json --receipt target/ripr/reports/agent-receipt.json [--out target/ripr/reports/test-oracle-assistant-proof.json]
  ripr assistant-loop health --proof target/ripr/reports/test-oracle-assistant-proof.json [--out target/ripr/reports/assistant-loop-health.json]

Policy & Gate:
  ripr gate check --base REV [--head HEAD] [--mode acknowledgeable|visible-only|baseline-check|calibrated-gate] [--label LABEL] [--labels-json PATH] [--out target/ripr/reports/gate-decision.json]
  # one-command CI gate: review-comments then gate evaluate; exit 3 blocked, 2 could not complete
  ripr gate evaluate --pr-guidance PATH [--mode visible-only|acknowledgeable|baseline-check|calibrated-gate] [--baseline PATH] [--labels-json PATH] [--out target/ripr/reports/gate-decision.json]
  # acknowledgeable mode blocks eligible gaps unless the PR carries the configured waiver label (default: ripr-waive)
  # baseline-check and calibrated-gate modes require --baseline PATH (otherwise exit 2, config_error)
  ripr baseline create --from target/ripr/reports/gate-decision.json [--root PATH] [--out .ripr/gate-baseline.json] [--dry-run] [--force]
  ripr baseline diff --baseline .ripr/gate-baseline.json --current target/ripr/reports/gate-decision.json [--root PATH] [--out target/ripr/reports/baseline-debt-delta.json] [--out-md target/ripr/reports/baseline-debt-delta.md]
  ripr baseline update --baseline .ripr/gate-baseline.json --current target/ripr/reports/gate-decision.json --remove-resolved [--root PATH] [--out .ripr/gate-baseline.json]
  ripr zero status --delta target/ripr/reports/baseline-debt-delta.json [--baseline .ripr/gate-baseline.json] [--gap-ledger target/ripr/reports/gap-decision-ledger.json] [--gate target/ripr/reports/gate-decision.json] [--root PATH] [--out target/ripr/reports/ripr-zero-status.json] [--out-md target/ripr/reports/ripr-zero-status.md]
  ripr policy readiness [--gate-decision target/ripr/reports/gate-decision.json] [--baseline-delta target/ripr/reports/baseline-debt-delta.json] [--out target/ripr/reports/policy-readiness.json] [--out-md target/ripr/reports/policy-readiness.md]
  ripr policy operations --policy-readiness target/ripr/reports/policy-readiness.json [--waiver-aging target/ripr/reports/waiver-aging.json] [--suppression-health target/ripr/reports/suppression-health.json] [--out target/ripr/reports/policy-operations.json] [--out-md target/ripr/reports/policy-operations.md]
  ripr policy history --current target/ripr/reports/policy-operations.json [--history .ripr/policy-history.jsonl] [--commit HEAD] [--pr-number 123] [--out target/ripr/reports/policy-history.json] [--out-md target/ripr/reports/policy-history.md] [--out-jsonl .ripr/policy-history.jsonl]
  ripr policy promote --to baseline-check --operations target/ripr/reports/policy-operations.json [--history target/ripr/reports/policy-history.json] [--out target/ripr/reports/policy-promotion-baseline-check.json] [--out-md target/ripr/reports/policy-promotion-baseline-check.md]
  ripr policy preview-promote --language typescript --class boundary_gap [--evidence target/ripr/reports/preview-promotion-evidence.json] [--out target/ripr/reports/preview-promotion-typescript-boundary-gap.json] [--out-md target/ripr/reports/preview-promotion-typescript-boundary-gap.md]
  ripr policy waiver-aging [--ledger target/ripr/reports/pr-evidence-ledger.json] [--history .ripr/pr-evidence-ledger.jsonl] [--out target/ripr/reports/waiver-aging.json] [--out-md target/ripr/reports/waiver-aging.md]
  ripr policy suppression-health [--root .] [--manifest .ripr/suppressions.toml] [--out target/ripr/reports/suppression-health.json] [--out-md target/ripr/reports/suppression-health.md]

Reports:
  ripr reports index [--reports-dir target/ripr/reports] [--review-dir target/ripr/review] [--out target/ripr/reports/index.json]
  ripr reports ci-packet [--root .]
  ripr reports ci-summary [--root .] [--base-ref main] >> "$GITHUB_STEP_SUMMARY"
  ripr reports gap-ledger (--records PATH | --repo-exposure PATH | --check-output PATH) [--out target/ripr/reports/gap-decision-ledger.json]
  ripr reports kani --input PATH --binding PATH [--root .] [--out PATH] [--out-md PATH]
  ripr reports ts-limitations --check-output <path> [--out target/ripr/reports/typescript-limitations.json]
  ripr reports ts-false-actionable --corpus <path> [--out target/ripr/reports/typescript-false-actionable-audit.json]
  ripr receipt write --gap <canonical_gap_id> --verify-command "<cmd>" --status <verify_status> [--packet <packet_id>] [--out PATH] [--json]
  ripr receipt check [--path PATH] [--gap <canonical_gap_id>]
  ripr feedback record --snapshot ID --reason CODE [--item ID] [--root PATH] [--json]
  ripr feedback export [--root PATH] [--route-quality PATH] [--out PATH] [--json]

What it does:
  Reads changed Rust code (Python and TypeScript in preview), creates
  mutation-like change points, and estimates whether tests appear to reach, infect,
  propagate, and reveal the changed behavior through meaningful oracles. It
  does not run mutants.

Quick start (one command per group):
  ripr doctor                                             # setup
  ripr check                                              # ordinary first value
  ripr repair [<item>] --root .                           # repair
  ripr first-pr --root . --base BASE --head HEAD          # PR evidence
  ripr init --ci github                                   # advisory CI
  # Replace BASE with your PR base ref.
  ripr reports index                                      # reports

Start-here path:
  - `ripr doctor` checks whether the local workspace and config can produce evidence.
  - `ripr check` is the ordinary first-value analysis; `ripr pilot` is the guided repo-adoption workflow.
  - `ripr repair`, `ripr continue`, and `ripr status` are the ordinary repair transaction; `ripr agent repair` and `ripr agent status` stay as the advanced spellings, `ripr agent card` is the compact default handoff for one gap, and the lower-level brief, packet, verify, and receipt commands remain available for control and debugging.
  - `ripr first-pr` and `ripr start-here` compose `target/ripr/reports/start-here.{json,md}` from existing artifacts; they do not run analysis or repair a gap.
  - Safe next action means repair one named gap, regenerate a missing or malformed artifact, or stop on no-action.
  - Missing artifact, stale evidence, wrong root, malformed artifact, and no actionable gap are explicit recovery states.
  - Verify command, receipt command, and receipt path are the static proof rail; receipts are advisory, not runtime adequacy or gate approval.
  - Preview-limited evidence stays syntax-first and advisory, with static limits before repair language.
"#;
