# RIPR-SPEC-0185: CLI analysis progress on stderr

Status: proposed

Owner: product / cli

Created: 2026-09-29

Linked proposal:

Linked ADRs:

Linked plan:

Linked issues:

- #4810 — CLI stderr stages and bounded heartbeats (this slice)
- #4957 — time-based heartbeat cadence so long walks never go silent
- #5019 — pilot (primary first-run command) joins the same stderr stream
- #10727 — `ripr pilot -v` prints a per-stage timing table on stderr
- #8643 — default stderr projects honest seam `processed_<n>_of_<total>` on
  repo-inventory walks (not only under `RIPR_REPO_EXPOSURE_LATENCY_TRACE`)
- #2608 — parent shared progress contract (not closed here)
- #4829 — live producer-owned progress events (PR A; this slice consumes that
  contract and does not replace it)
- #4193 — stale draft producer; superseded as the live PR A writer by #4829
- #4811 — LSP work-done mapping (forbidden here)

Linked PRs:

Support-tier impact:

- None. Stderr progress is advisory visibility. It does not change findings,
  gates, support-tier labels, required CI, or release scope.
  [docs/status/SUPPORT_TIERS.md](../status/SUPPORT_TIERS.md)

Policy impact:

- None. No new env var, config key, workflow, or exception ledger.

## Problem

`ripr check` can stay silent on stderr for a long analysis while stdout is
reserved for findings. Users and CI cannot tell active work from a hang
without scraping logs. Copying LSP progress into the CLI would invent a
second stage vocabulary.

## Behavior

1. The check application pipeline emits optional producer-owned
   `AnalysisProgressEvent` records at actual boundaries: `loading_input`,
   `analyzing`, `building_output`, and one terminal `completed`,
   `cancelled`, or `failed`. Counters stay `None` until the producer has an
   honest denominator. A repo-inventory evidence walk that knows how many
   seams it will evaluate reports that pair on further `analyzing` events as
   `completed_units` / `total_units` (#8643). Elapsed time is observational
   and is not analysis identity.
2. The CLI projects those events onto stderr only:
   `ripr progress: <stage> [<scope>]` and, while a stage stays active,
   `ripr progress: <stage> still active after <elapsed class>`.
   When both counters are present, those lines also include
   `processed_<n>_of_<total>` (no slash, percent, or ETA). Heartbeats repeat
   the last honest pair. `ripr pilot` projects the same producer-owned stream
   at repo scope while its repo inventory runs, including the cold-cache
   deadline extension, so the primary first-run command is never minutes of
   unexplained silence (#5019). Pilot adds no stage vocabulary of its own.
3. Non-TTY / CI lines are newline-delimited and contain no ANSI or carriage
   returns. A TTY may reuse one line, pads overwrites to the longest prior
   progress line, and stays silent below a 250ms minimum-duration threshold.
   A TTY stage that remains active past that threshold becomes visible even
   if the producer event arrived during the silence window.
   A non-TTY stream holds its stage lines and the `completed` terminal for the
   first 2s (`non_tty_hold`), so a run that finishes sooner prints nothing; a
   longer run prints the current stage once, then heartbeats as below. A failed
   or cancelled terminal still prints, preceded by the stage in flight.
   `RIPR_PROGRESS` removes the hold (immediate lines); `--quiet` and
   `RIPR_QUIET` still win.
4. Heartbeats repeat only the current producer stage, start after 2s (on a
   held non-TTY stream, one `heartbeat_every` after the disclosed stage line,
   about 10s into the run), and are
   time-throttled to at most one line every 8 seconds of stage activity for as
   long as the stage stays active (#4957). There is no per-run count ceiling on
   the STANDARD policy, so a minutes-long repo walk never goes silent; line
   growth stays one line per `heartbeat_every` of stage time, and policies
   that need a hard count stop can still set one.
5. JSON, SARIF, GitHub annotations, and other machine stdout formats remain
   byte-identical whether progress is emitted or `--quiet` is set. Machine
   formats do not implicitly disable stderr progress.
6. `--quiet` suppresses every non-error progress record and heartbeat.
   Command errors still go to stderr.
7. Unknown totals never render as a percentage or ETA. Absolute paths,
   source text, and environment values never enter progress lines.
8. A sink or rendering failure cannot turn successful analysis into failure.
   The CLI holds producer `completed` until artifact writing and stdout
   succeed; a later command failure projects `failed` and never `completed`.
9. Removing the producer sink makes the CLI discriminator lose its stage
   evidence. This slice does not add analyzer stages, LSP mapping, or a
   speed claim.
10. `ripr pilot -v` prints a stage timing table on stderr after a complete
    run (#10727). It is separate from the producer progress stream: the rows
    are `load_change`, `inventory`, `change_classification` (the current
    change's own classification past the seam limit), `diff_only_files`,
    `seam_budget`, `language_scan` and `write_artifacts`, then `total`, each with elapsed
    milliseconds, and an `items=` count where the stage has one (changed
    files, seams). Beneath `inventory` the table lists the inventory's own
    phases that ran, as `inventory.collect_workspace`, `inventory.cache_load`,
    `inventory.parse_index`, `inventory.apply_oracle_policy`,
    `inventory.seams`, `inventory.evidence`, `inventory.classify` and
    `inventory.cache_store`. They are read from the existing latency-phase
    reports on the analysis thread, not timed again, so a warm-cache run
    shows its cache load and a cold run shows the compute phases; the
    sidecar carries the same rows. A phase reported more than once adds into
    one row. `inventory` and `diff_only_files` are omitted when Rust is
    disabled, because neither runs. `total` runs from the start of the analysis through the last recorded stage and
    also covers bookkeeping between stages, so rows need not sum to it. The
    table is wall-clock and observational: it appears only on stderr under
    the explicit `-v`, never in stdout or any pilot artifact other than the
    item 11 sidecar, so those stay byte-identical with and without `-v`. It prints nothing on a timeout or
    an error, and it is written through the terminal-safe stderr path so it
    does not join a held-open TTY progress row. It adds no analyzer stage
    and no speed claim.
11. Under `-v` a complete run also writes `pilot-timings.json` beside
    `pilot-summary.json`, after every other artifact (#10727):
    `{"schema_version": 1, "kind": "pilot_timings", "stages": [{"stage",
    "elapsed_ms", "items"?}], "total_ms"}`, with the stage names, order and
    omissions of the table. It is the only place a wall-clock value is
    written to disk, so it is not byte-stable and is not listed in the
    summary. A run without `-v`, and a timeout run, remove a prior run's
    sidecar instead of leaving it as their own. A failed sidecar write drops
    any prior sidecar, warns on stderr and does not fail the run; if the
    prior sidecar cannot be dropped the run fails rather than leave it as
    current. The table and the sidecar report one `total`, fixed after the
    last stage is recorded.

## Required Evidence

- A sample `ripr check --format json` parses stdout while stderr carries
  producer stage tokens and no control sequences.
- Diff-format and post-analysis artifact-error controls use a small isolated
  Rust crate with a valid, nonempty predicate diff. JSON must name the changed
  predicate; SARIF and GitHub must contain located finding records. Loud/quiet
  pairs share the same fixture root, whose manifest stops workspace and config
  ancestor lookup. These progress/output controls do not assert whole-workspace
  indexing or a latency envelope (#5090).
- The same JSON or SARIF stdout bytes are emitted with `--quiet`; quiet
  stderr has no `ripr progress:` lines.
- A missing diff projects `failed` and never `completed`.
- `ripr check --help` documents stderr, `--quiet`, unknown totals, and the
  no-speed-claim boundary, and does not emit progress.
- A long-running `ripr pilot` fixture emits stage and heartbeat evidence on
  stderr while `pilot-summary.json` stays byte-identical with `--quiet`;
  a pilot deadline closes the progress run as `cancelled`, never
  `completed` (#5019). The controller projects that line itself, so a
  timed-out run ends with exactly one `cancelled [repo]` even when the
  worker is stuck past its cancel grace (#5444).
- `ripr pilot -v` on a fixture prints the stage table on stderr, prints no
  table without `-v`, and leaves stdout and `pilot-summary.json` bytes
  unchanged (#10727).
- Unit tests reject path-like, percent, and ETA progress lines; throttle
  heartbeats and show no 10s window of a minutes-long stage stays silent;
  isolate a broken writer; and show that omitting the producer
  sink leaves the observer empty.
- Honest seam counters render as `processed_<n>_of_<total>` on the default
  stderr stream and on heartbeats; an incomplete pair (count without a
  total) stays unquantified; an oversized token is omitted rather than
  rendered unsafe (#8643).

## Non-Goals

- LSP `workDoneProgress` mapping (#4811)
- Analyzer optimization or latency envelopes (#1578 / #1604)
- Closing parent #2608
- A new UI crate, env var, or config-file progress authority
- Per-file or per-probe event flood
- Invented percentages, ETAs, or a second stage vocabulary

## Acceptance Examples

1. `ripr check --root <sample> --diff <sample.diff> --format json` writes
   findings JSON on stdout and `ripr progress: loading_input [diff]` then
   `analyzing` then `completed` on stderr.
2. Adding `--quiet` keeps stdout bytes identical and drops progress from
   stderr.
3. `--format sarif` and `--format github` with and without `--quiet` produce
   identical stdout.
4. `--diff` pointing at a missing file, or a diff ripr cannot use (supplied
   or read from Git; malformed, combined or conflict-marked, exit 2 with
   `unsupported_input`, #17342), exits non-zero, prints the real error,
   projects no `failed` line (the path is input the user can fix, #9922), and
   never `completed`. An unresolvable base, unusable root, or invalid config
   or suppression policy behaves the same, as does a `ripr context` or
   `ripr explain` selector miss (#9244, #13239), and a `ripr doctor` run
   whose report carries failed checks (exit 3): the diagnosis completed and
   its `!` rows are the answer, so no terminal line follows them, and a run
   past the quiet window ends on its last stage line (#20301). Genuine
   internal failures still project `ripr progress: failed`.
5. A TTY run that finishes under 250ms emits no stage spray.
5a. A non-TTY human-format run that finishes under 2s emits no progress; one past 2s prints its stage and `completed`; `RIPR_PROGRESS` forces immediate lines.
6. A blocked analyzing stage keeps emitting heartbeats at most one per 8
   seconds of stage time; no 10s window of a minutes-long stage is silent.
   The STANDARD policy places no per-run count ceiling, so the former
   16-line cap is gone (#4957).
7. `ripr pilot` on a cold workspace projects `loading_input [repo]`,
   `analyzing [repo]`, and heartbeats on stderr; `pilot --quiet` drops the
   whole stream while `pilot-summary.json` and terminal stdout stay
   byte-identical (#5019).

## Test Mapping

- `crates/ripr/src/app/progress/tests.rs::check_progress_reports_real_boundaries_without_invented_totals`
- `crates/ripr/src/app/progress/tests.rs::missing_diff_fails_after_loading_input_without_false_completion`
- `crates/ripr/src/app/progress/tests.rs::progress_sink_panic_cannot_change_analysis_result`
- `crates/ripr/src/app/progress/tests.rs::no_sink_path_stays_available`
- `crates/ripr/src/app/progress/tests.rs::cancelled_token_through_check_emits_cancelled_not_completed`
- `crates/ripr/src/cli/progress/tests.rs::non_tty_stage_lines_are_newline_delimited_and_path_free`
- `crates/ripr/src/cli/progress/tests.rs::unknown_totals_never_render_as_percentage_or_eta`
- `crates/ripr/src/cli/progress/tests.rs::known_seam_totals_render_processed_n_of_total_without_slash_or_percent`
- `crates/ripr/src/cli/progress/tests.rs::heartbeat_repeats_last_honest_units_without_slash`
- `crates/ripr/src/cli/progress/tests.rs::oversized_unit_token_is_omitted_rather_than_rendered_unsafe`
- `crates/ripr/src/app/progress/tests.rs::repo_inventory_with_progress_forwards_honest_seam_units`
- `crates/ripr/src/analysis/test_grip_evidence/tests.rs::evidence_for_seams_reports_honest_units_to_the_inventory_listener`
- `crates/ripr/src/analysis/inventory_progress/tests.rs::nested_listeners_restore_the_outer_reporter`
- `crates/ripr/src/cli/progress/tests.rs::tty_short_run_does_not_flash_completed`
- `crates/ripr/src/cli/progress/tests.rs::tty_short_failure_still_projects_failed`
- `crates/ripr/src/cli/progress/tests.rs::tty_and_non_tty_share_stage_tokens`
- `crates/ripr/src/cli/progress/tests.rs::failure_terminal_never_emits_completed`
- `crates/ripr/src/cli/progress/tests.rs::cancelled_terminal_never_emits_completed`
- `crates/ripr/src/cli/progress/tests.rs::abandon_with_scope_closes_a_run_the_worker_never_started`
- `crates/ripr/src/cli/commands/pilot_tests.rs::a_worker_stuck_past_the_grace_still_ends_with_one_cancelled_line`
- `crates/ripr/src/cli/progress/tests.rs::projection_tokens_cover_the_closed_producer_vocabulary`
- `crates/ripr/src/cli/progress/tests.rs::rendering_failure_is_isolated`
- `crates/ripr/src/cli/progress/tests.rs::non_tty_fast_run_prints_no_progress_including_completed`
- `crates/ripr/src/cli/progress/tests.rs::fast_human_pipe_holds_check_and_explain_progress`
- `crates/ripr/src/cli/progress/tests.rs::non_tty_run_past_the_hold_still_prints_stage_and_completed`
- `crates/ripr/src/cli/progress/tests.rs::non_tty_held_stream_heartbeats_one_interval_after_disclosure`
- `crates/ripr/src/cli/progress/tests.rs::non_tty_success_past_the_hold_between_ticks_discloses_the_stage`
- `crates/ripr/src/cli/progress/tests.rs::non_tty_fast_failure_keeps_stage_context_before_failed`
- `crates/ripr/src/cli/progress/tests.rs::progress_env_zeroes_the_non_tty_hold_and_only_there`
- `crates/ripr/src/cli/progress/tests.rs::heartbeat_is_throttled_and_bounded`
- `crates/ripr/src/cli/progress/tests.rs::standard_heartbeat_spans_long_repo_walks_without_a_ten_second_gap`
- `crates/ripr/src/cli/progress/tests.rs::tty_suppressed_stage_becomes_visible_once_min_visible_elapses`
- `crates/ripr/src/cli/progress/tests.rs::tty_overwrite_clears_a_longer_previous_line`
- `crates/ripr/src/cli/progress/tests.rs::tty_overwrite_pads_to_the_longest_prior_line`
- `crates/ripr/src/cli/progress/tests.rs::held_completed_waits_for_command_commit`
- `crates/ripr/src/cli/progress/tests.rs::drop_without_commit_converts_held_completed_to_failed`
- `crates/ripr/src/cli/progress/tests.rs::unsafe_constructed_lines_are_rejected`
- `crates/ripr/src/cli/help/tests.rs::check_help_mentions_repo_badge_formats_and_examples`
- `crates/ripr/tests/cli_progress.rs::check_json_stdout_parses_while_progress_stays_on_stderr`
- `crates/ripr/tests/cli_progress.rs::check_quiet_keeps_json_stdout_byte_identical_and_drops_progress`
- `crates/ripr/tests/cli_progress.rs::check_sarif_stdout_is_unchanged_by_progress`
- `crates/ripr/tests/cli_progress.rs::check_github_stdout_is_unchanged_by_progress`
- `crates/ripr/tests/cli_progress.rs::check_worktree_projects_worktree_scope_on_stderr`
- `crates/ripr/tests/cli_progress.rs::check_progress_failure_emits_failed_not_completed`
- `crates/ripr/tests/cli_progress.rs::check_quiet_failure_keeps_errors_and_drops_progress`
- `crates/ripr/tests/cli_progress.rs::check_unwritable_artifact_projects_failed_not_completed`
- `crates/ripr/tests/cli_progress.rs::check_unusable_diff_prints_error_without_a_failed_progress_line`
- `crates/ripr/tests/cli_progress.rs::check_help_does_not_spray_progress`
- `crates/ripr/src/cli/commands/pilot_tests.rs::pilot_progress_run_emits_stage_heartbeat_and_cancelled_on_timeout`
- `crates/ripr/src/cli/commands/pilot_tests.rs::pilot_progress_stream_absent_when_quiet_or_sink_removed`
- `crates/ripr/tests/cli_progress.rs::pilot_projects_repo_stages_on_stderr_and_keeps_packet_bytes_unchanged`
- `crates/ripr/src/cli/commands/pilot_timings_tests.rs::the_table_lists_each_stage_in_order_with_its_item_count_and_a_total`
- `crates/ripr/src/cli/commands/pilot_timings_tests.rs::a_recorded_span_measures_the_time_since_its_start`
- `crates/ripr/src/cli/commands/pilot_timings_tests.rs::the_json_sidecar_mirrors_the_table_stages_and_omits_absent_counts`
- `crates/ripr/src/cli/commands/pilot_timings_tests.rs::a_finished_run_reports_one_total_in_the_table_and_the_sidecar`
- `crates/ripr/src/cli/commands/pilot_timings_tests.rs::inventory_phases_become_named_rows_and_ignore_everything_else`
- `crates/ripr/src/analysis/resource_cost/tests.rs::recorded_phases_capture_this_threads_reports_and_nothing_else`
- `crates/ripr/tests/cli_progress.rs::verbose_pilot_prints_a_stage_table_and_leaves_stdout_and_packet_bytes_unchanged`
- `crates/ripr/tests/cli_progress.rs::verbose_pilot_fails_rather_than_leave_an_unwritable_sidecar_as_current`
- `crates/ripr/tests/cli_progress.rs::verbose_pilot_names_the_cold_inventory_phases_and_then_the_cache_load`

## Implementation Mapping

- `crates/ripr/src/app/progress.rs` — closed event/sink contract
- `crates/ripr/src/app/check.rs` — producer boundaries on the check path
- `crates/ripr/src/analysis/inventory_progress.rs` — scoped seam-count listener
- `crates/ripr/src/analysis/test_grip_evidence.rs` — honest evidence-walk units
- `crates/ripr/src/cli/progress.rs` — stderr projection, heartbeat, TTY policy
- `crates/ripr/src/cli/commands/check.rs` — `--quiet` and sink wiring
- `crates/ripr/src/cli/commands/pilot.rs` — `--quiet` and sink wiring on the
  pilot repo inventory, including the cold-cache deadline extension (#5019)
- `crates/ripr/src/analysis/resource_cost.rs` — thread-local latency-phase
  recorder (#10727)
- `crates/ripr/src/cli/commands/pilot_timings.rs` — `pilot -v` stage timing
  table (#10727)
- `crates/ripr/src/cli/help/core.rs` — user-facing contract

## Metrics

- `cli_progress_stage_events` — producer stages observed by the CLI sink
- `cli_progress_heartbeats` — throttled heartbeat lines emitted
