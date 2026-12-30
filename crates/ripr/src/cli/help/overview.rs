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

Usage lines: `[...]` is optional, `(a | b)` is a choice, `...` repeats a flag,
and `[options]` means more flags exist: see `ripr help <command>`. Values are
placeholders (PATH, REV, ID); defaults and example paths are in
`ripr help <command>`, not here.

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
  ripr doctor [--root PATH] [--json] [--timings] [--quiet] [--profile analysis|source-build]
  ripr capabilities [--language NAME] [--json | --markdown]
  ripr completions <bash|zsh|fish|powershell>
  ripr init [--root PATH] [--ci github|gitlab] [--mcp] [--agents TARGET]... [--dry-run] [--force]
  ripr config show [--root PATH] [--json]
  ripr config validate [--root PATH]
  ripr cache status [--root PATH] [--json]
  ripr cache export [--root PATH] --out NEW_DIRECTORY
  ripr cache clear [--root PATH] [--dry-run] [--force]

Analysis:
  ripr pilot [--root PATH] [--base REV] [--out PATH] [--mode draft] [--max-seams N] [--timeout-ms MS] [--format json] [--quiet]
  ripr check [--base REV] [--worktree] [--diff PATH] [--mode draft] [--format FORMAT] [options]
  ripr diff [--root PATH] [--base REV] [--head REV] [--mode draft] [--format FORMAT] [--json] [--no-unchanged-tests]
  ripr explain [--base REV] [--worktree|--committed|--diff PATH] [options] <finding-id|file:line>
  ripr context [--base REV] [--worktree|--committed|--diff PATH] [options] --at <finding-id|file:line>
  ripr rerun --changed-test PATH[::TEST_NODE] [--before PATH] [--root PATH] [--json] [--out PATH] [--check-parity]
  ripr rerun --gap CANONICAL_GAP_ID --gap-ledger PATH [--before PATH] [--root PATH] [--json] [--out PATH] [--check-parity]
  ripr evidence-health [--root PATH] [--out PATH] [--out-md PATH] [--mutation-calibration PATH] [--quiet]
  ripr calibrate cargo-mutants --mutants-json PATH --repo-exposure-json PATH [--format md|markdown|text|json] [--out PATH]

Repair:
  ripr repair [<item>] [--root PATH] [--base REV] [--json] [--quiet]
  ripr continue [--attempt ID] [--root PATH] [--json] [--quiet]
  ripr status [--attempt ID] [--root PATH] [--json] [--quiet]

Editor & Agent:
  ripr lsp [--stdio]
  ripr mcp [--stdio] [--root PATH]
  ripr agent repair --root PATH --seam-id ID --phase before [options]   [advanced]
  ripr agent repair --root PATH (--attempt ID | --seam-id ID) --phase after [options]   [advanced]
  ripr agent repair --root PATH --attempt ID --phase verify --verify-authorized --verify-authority ID [options]   [advanced]
  ripr agent start --root PATH --seam-id ID [--out PATH] [--json]   [advanced]
  ripr agent brief --root PATH (--diff PATH|--base REV|--files PATHS|--seam-id ID) --json [options]   [advanced]
  ripr agent packet --root PATH (--seam-id ID | --gap-ledger PATH --gap-id ID) --json [--out PATH]   [advanced]
  ripr agent card --root PATH --seam-id ID [--json]   [advanced]
  ripr agent stub --root PATH (--seam-id ID | --at FILE:LINE [--kind FAMILY]) [--was CONDITION] [--write] [--json]   [advanced]
  ripr agent verify --root PATH --before PATH --after PATH [--gap-id ID] --json [--out PATH]   [advanced]
  ripr agent verify-execute --root PATH --packet PATH --result-json PATH --authorize [--cancel-after-ms MS] --json   [advanced]
  ripr agent receipt --root PATH --verify-json PATH --seam-id ID --json [options]   [advanced]
  ripr agent status --root PATH [--json] [options]   [advanced]
  ripr agent review-summary --root PATH [--json]   [advanced]
  ripr swarm queue [--root PATH] [--gap-ledger PATH] [--language NAME] [--top N] [--json | --format json]
  ripr swarm ingest [--root PATH] --result PATH [--json | --format json]
  ripr plus (--repo-exposure-summary PATH|--gap-ledger PATH) [--root PATH] [--check]

PR & Review:
  ripr outcome --before PATH --after PATH [--format md|markdown|text|json] [--out PATH]
  ripr first-pr [--root PATH] [--base REV] [--head REV] [--gap-ledger PATH] [--check-output PATH] [--first-action PATH] [--review-comments PATH] [--agent-packet PATH] [--gate-decision PATH] [--receipts-dir PATH] [--output-dir PATH] [--check|--run-chain]
  ripr start-here [same options as first-pr]   [compatibility]
  ripr first-action [--root PATH] (--pr-guidance PATH|--assistant-proof PATH|--gap-ledger PATH|--ledger PATH) [--out PATH] [options]
  ripr review-comments --root PATH --base SHA --head SHA [--gap-ledger PATH] [--check-output PATH] [--suppression-policy PATH] [--timeout-ms MS] [--out PATH]
  ripr pr-summary [--root PATH] [--check] [--baseline PATH]
  ripr pr-evidence [--base REV] [--head REV] [--root PATH] [--check] [options]
  ripr impacted-evidence [--pr-evidence PATH] [--label LABEL] [--labels CSV] [--check]
  ripr annotations [--comments PATH] [--out PATH] [--check]
  ripr pr-ledger record --pr-number N --base SHA --head SHA (--gate PATH|--baseline-delta PATH|--zero-status PATH|--pr-guidance PATH|--gap-ledger PATH) [--root PATH] [--label LABEL]... [--recommendation-calibration PATH] [--agent-receipt PATH] [--coverage PATH] [--history PATH] [--out PATH] [--out-md PATH] [--out-jsonl PATH]
  ripr pr-comments existing [--root PATH] [--raw PATH|-] [--out PATH]
  ripr pr-comments plan --pr-guidance PATH [--existing-comments PATH] [--mode off|plan|inline] [--out PATH] [options]
  ripr pr-comments requests --pull-request N --head-sha SHA [--root PATH] [--plan PATH] [--output-dir PATH]
  ripr pr-comments summary --pull-request N --head-sha SHA [--root PATH] [--pr-guidance PATH] [--raw PATH|-] [--run-url URL] [--output-dir PATH]
  ripr pr-review front-panel (--pr-guidance PATH|--first-action PATH|--assistant-proof PATH|--assistant-health PATH|--ledger PATH) [options]
  ripr coverage-grip frontier (--ledger PATH|--baseline-delta PATH|--zero-status PATH) [--coverage PATH] [--out PATH] [--out-md PATH]
  ripr assistant-loop proof --pr-guidance PATH --agent-packet PATH --before PATH --after PATH --receipt PATH [--root PATH] [--gate-decision PATH] [--ledger PATH] [--coverage-frontier PATH] [--out PATH] [--out-md PATH]
  ripr assistant-loop health --proof PATH [--root PATH] [--out PATH] [--out-md PATH]

Policy & Gate:
  ripr gate [--pr-guidance PATH | --gap-ledger PATH] [--mode MODE] [--out PATH] [options]
  # with evaluator flags runs gate evaluate; with no arguments prints gate help
  ripr gate check --base REV [--head REV] [--mode acknowledgeable|visible-only|baseline-check|calibrated-gate] [--label LABEL] [--labels-json PATH] [--out PATH] [options]
  # one-command CI gate: review-comments then gate evaluate; exit 3 blocked, 2 could not complete
  ripr gate evaluate --pr-guidance PATH [--mode visible-only|acknowledgeable|baseline-check|calibrated-gate] [--baseline PATH] [--labels-json PATH] [--out PATH] [options]
  # acknowledgeable mode blocks eligible gaps unless the PR carries the configured waiver label (default: ripr-waive)
  # baseline-check and calibrated-gate modes require --baseline PATH (otherwise exit 2, config_error)
  ripr baseline create (--from PATH | --from-check PATH) [--root PATH] [--out PATH] [--dry-run] [--force]
  ripr baseline diff --baseline PATH --current PATH [--root PATH] [--out PATH] [--out-md PATH]
  ripr baseline update --baseline PATH --current PATH --remove-resolved [--migrate-legacy-identities] [--root PATH] [--out PATH]
  ripr zero status --delta PATH [--baseline PATH] [--gap-ledger PATH] [--gate PATH] [--pr-guidance PATH] [--recommendation-calibration PATH] [--root PATH] [--out PATH] [--out-md PATH]
  ripr policy readiness [--gate-decision PATH] [--baseline-delta PATH] [--out PATH] [--out-md PATH] [options]
  ripr policy operations --policy-readiness PATH [--waiver-aging PATH] [--suppression-health PATH] [--out PATH] [--out-md PATH] [options]
  ripr policy history [--root PATH] --current PATH [--history PATH] [--commit REV] [--pr-number N] [--out PATH] [--out-md PATH] [--out-jsonl PATH]
  ripr policy promote [--root PATH] --to baseline-check --operations PATH [--history PATH] [--out PATH] [--out-md PATH]
  ripr policy preview-promote [--root PATH] --language typescript --class boundary_gap [--evidence PATH] [--out PATH] [--out-md PATH]
  ripr policy waiver-aging [--root PATH] [--ledger PATH] [--history PATH] [--out PATH] [--out-md PATH]
  ripr policy suppression-health [--root PATH] [--manifest PATH] [--out PATH] [--out-md PATH]

Reports:
  ripr reports index [--root PATH] [--reports-dir PATH] [--review-dir PATH] [--receipts-dir PATH] [--workflow-dir PATH] [--out PATH] [options]
  ripr reports ci-packet [--root PATH] [--step NAME]... [--quiet]
                         [--suppression-policy PATH]
  ripr reports ci-summary [--root PATH] [--base-ref REF] [options] >> "$GITHUB_STEP_SUMMARY"
  ripr reports gap-ledger (--records PATH | --repo-exposure PATH | --check-output PATH) [--root PATH] [--out PATH] [--out-md PATH]
  ripr reports kani --input PATH --binding PATH [--root PATH] [--out PATH] [--out-md PATH]
  ripr reports ts-limitations --check-output PATH [--root PATH] [--out PATH] [--out-md PATH]
  ripr reports ts-false-actionable --corpus PATH [--root PATH] [--out PATH] [--out-md PATH]
  ripr receipt write --gap <canonical_gap_id> --verify-command "<cmd>" --status <verify_status> [--packet <packet_id>] [--current-head SHA] [--root PATH] [--out PATH] [--json]
  ripr receipt check [--path PATH] [--ledger PATH] [--gap <canonical_gap_id>] [--root PATH] [--json]
  ripr feedback record --snapshot ID --reason CODE [--item ID] [--root PATH] [--json] [options]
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
  - `ripr first-pr` and `ripr start-here` compose `target/ripr/reports/start-here.{json,md}` from existing artifacts; they do not run analysis or repair a gap. Pass `--run-chain` to make the missing artifacts first.
  - Safe next action means repair one named gap, regenerate a missing or malformed artifact, or stop on no-action.
  - Missing artifact, stale evidence, wrong root, malformed artifact, and no actionable gap are explicit recovery states.
  - Verify command, receipt command, and receipt path are the static proof rail; receipts are advisory, not runtime adequacy or gate approval.
  - Preview-limited evidence stays syntax-first and advisory, with static limits before repair language.
"#;
