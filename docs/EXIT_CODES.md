# Exit Codes

ripr uses three ordinary command exit codes, plus standalone Unix check interruption:

| Code | Meaning |
|------|---------|
| `0`  | The command completed. |
| `2`  | The command could not complete: usage, parse, operational, or internal error. |
| `3`  | ripr declined: the command ran and reached a blocking result, or a request it will not run (the output says why). |
| `130` | Supported standalone Unix `check` analysis was interrupted. |

A command family run without a subcommand (for example `ripr cache`,
`ripr agent` or `ripr reports`) is its own catalogued command: it prints that
family's surface on stdout and exits `0`, as bare `ripr` and `ripr help` do.
A script that builds the subcommand from a variable should check the variable
is set; an empty one runs the surface listing, not an action.

`ripr check` is advisory: it exits `0` whether or not it found gaps, including
`exposed` and `weakly_exposed` findings. A non-zero exit from `check` means the
analysis did not complete, not that it disapproved of your diff. The blocking
decision belongs to `ripr gate evaluate`, which exits `3` when the gate blocks
after writing its report. Bare `ripr gate` prints help and exits `0`. With
evaluator flags (for example, `ripr gate --pr-guidance PATH`), it runs
the same evaluator and uses its exit codes. `ripr gate check --base REV` runs `review-comments`
and then the same evaluation, with the same exit codes. If `review-comments`
cannot complete, gate check exits `2` (config_error); it never passes. That includes a root inside the Cargo project the changed Rust files belong to (`cd src`, `--root src`, `cd docs`) that has no project manifest of its own: review-comments refuses it, naming the directory to pass as `--root` when it could read the project's diff, because from such a root those files are not read as a package's code. A root that holds every changed package below it (`--root crates`), or its own `Cargo.toml`, is not refused, and a root with its own Python or TypeScript project file or `ripr.toml` is refused only for changed Rust files under it that no package owns (#21182). In `calibrated-gate` mode a changed Rust file the parser could not read, or one missing from the working tree the review read, also blocks (exit `3`), since no seam was judged for it; the other modes report it as an `advisory` warning (#14485, #17231). A changed file in a language ripr does not read is an `advisory` warning in every mode (#21218). When the exit is `0` and a changed file was not judged for one of these reasons, one stderr line names it (#21220). A run that ends before it decides removes the decision report an earlier run left, so the next step cannot read an old result as this one's (#21223). Do not build a CI gate on `check`'s exit code; read
its output, or run the gate.

The review behind the gate lists at most ten seams, and the gate judges only
those. When the cap may have left out seams on changed lines or in changed
functions, `calibrated-gate` blocks (exit `3`) by the same rule as an unparsed
file, and an acknowledgement label does not lift that block. The other modes
exit `0` with a warning, in the report and on stderr, that names how many
seams got no decision; a gap among them is not judged. Splitting the change
across functions usually brings each diff under the cap. One changed function
with more seams than the cap, or a change inside a nested function, cannot be
judged in full yet, so it stays blocked in `calibrated-gate` (#21204).

`calibrated-gate` also blocks (exit `3`) when the review read files that are
not the head commit's: another commit is checked out, or tracked files have
uncommitted changes. A gap in the head commit can be missing from such a
review. The other modes warn (#21184).

The exit `3` for an unparsed Rust file is for source files: with an unparsed
file under `tests/` the gate did not block in our runs. It also holds only when
the guidance carries no `ripr check` outcome. Guidance from
`review-comments --check-output`, as in the generated workflow, that records a
partial analysis is a `config_error` (exit `2`) in every mode.

## Why codes 2 and 3?

ripr uses exit code `2` for all could-not-complete conditions (not `1`) to
distinguish it from shell-level errors (which typically use `1`). Code `3` is
reserved for outcomes where the command itself ran to a deliberate, typed
answer — a blocking gate decision, or a refusal such as `ripr agent
verify-execute` declining a packet (the refusal JSON document is on stdout)
— so an orchestrator can branch on the exit status alone:

- `0`: the command completed (for `verify-execute`, the verification ran;
  read the disposition in the stdout JSON).
- `3`: the command completed by reaching a blocking decision or
  refusal; read the report or the stdout JSON document for the answer
  (standalone `ripr agent verify` is the exception: its refusal is named on
  stderr and stdout stays empty; see below. `ripr agent repair`,
  `ripr agent card` and `ripr agent stub` print their refusal document
  (`agent_card_refusal` / `rust_test_stub` `state: refused`), and the
  `ripr repair` / `ripr continue` / `ripr status` refusals the
  `cli_refusal` document (#14931), on stdout only
  with `--json`, with the prose on stderr; without it stdout stays empty and
  stderr names the cause. An unknown `--seam-id` is one refusal with
  one exit, `3`, on `agent start`, `agent card`, `agent stub`,
  `agent packet`, and `agent repair --phase before`. A known seam that
  agent policy withholds (#10712) is the same refusal (exit `3`) on
  `agent start`, `agent card`, `agent packet`, and
  `agent repair --phase before`; `agent stub` still produces the stub
  (exit `0`) with the omission disclosed in `warnings` and no repair
  journey offered. With `--json` the
  document is on stdout and the prose on stderr, except `agent start` and
  `agent repair --phase before`, whose
  refusals are prose on stderr with empty stdout; the exception to that
  exception is `agent repair --gap-id` on a gap whose repair packet is not
  ready, which exits `3` and, with `--json`, prints the `cli_refusal` document
  on stdout (#19533)).
- `2`: the invocation or operation failed; retrying differently is
  appropriate.

`ripr help --json` projects this ordinary completion mapping as a typed per-command `exit`
object (RIPR-SPEC-0190). Orchestrators that discover commands from that
document should branch on `exit`, not on free-text `stop_states`. External
standalone interruption (130 or native signal termination) is separate from
that completion metadata.

Every catalogued command answers `--help` with exit `0` and an unknown flag
with exit `2` and empty stdout (one `cli_refusal` document under its JSON
spelling). `crates/ripr/tests/cli_exit_code_contract.rs` checks this for every
`help --json` row and pins the set of commands that may exit `3`.

Error and panic diagnostics on stderr are best effort. If a stderr reader
closes after a JSON refusal has been written, the command retains that stdout
document and its original exit `2` or `3`. A failed panic diagnostic still
terminates with `2`; reporting it must not cause a recursive panic or abort.
Once `agent card` or `agent stub` reaches a named refusal, its stdout JSON
document is written first and the stderr prose is best effort: a closed
stderr reader keeps the stdout document and preserves exit `3`. An earlier analysis-stage failure can still exit `2`.
The refusal exit `3` also requires that the machine answer was delivered: for
`agent card`, `agent stub` and an unknown-seam `agent packet` under `--json`, a
refusal document that cannot be rendered or cannot be written to stdout (for
example a closed stdout reader) exits `2` instead, since no typed answer
reached the caller.

## When you see exit code 2

- **Analysis error**: the diff could not be read (a missing or unreadable
  `--diff` path, or a directory), the diff exceeded a hard language-neutral
  guard (the parse guards such as `RIPR_MAX_DIFF_CHANGED_LINES`, or the
  index guard `RIPR_MAX_DIFF_INDEX_FILES`: `diff_scope_oversized` with no
  analysis run), no changed file fits its language's changed-line limit
  (`RIPR_MAX_DIFF_CHANGED_RUST_LINES`, `_PYTHON_LINES` or
  `_TYPESCRIPT_LINES`; when any file fits, the run degrades into a partial
  scope that exits `0`, #13641), the
  base ref could not be resolved, or the workspace root could not be
  determined. A read diff whose typed outcome is `unsupported_input`
  (for example malformed input or a truncated declared hunk) exits `2`
  after writing its original report, including retained advisory findings,
  counts, input identity, limitations and recovery routes. JSON stdout remains
  one ordinary check or diff document, with `analysis_complete: false`; it is not
  replaced by a refusal envelope. This changes the earlier unsupported-input
  exit-`0` contract (#7440 for check, #7793 for diff). Empty or whitespace-only input stays complete
  `no_scope` with exit `0`; it does not establish analyzed behavior. A bare
  UTF-16 byte-order mark with no text after it is refused with exit `2`, unlike
  a zero-byte file; a mark followed only by whitespace still behaves like
  whitespace-only input (#17739).
  An `unsupported_input` run with `--write-artifact` neither creates nor
  replaces the requested reusable artifact; its report keeps direct-input
  drill-in commands rather than pointing to that unwritten artifact.
  A run that analyzed only
  part of its scope also exits `0`, with `partial_with_limitations`: a diff
  over the partial budget or over a per-language changed-line limit while
  some file still fits (a `limited_partial_scope` run; its limitation is
  named `diff_scope_oversized`, and files over their own limit are listed in
  `over_limit_files`), a changed Rust file the parser refused and read
  lexically, or a changed file whose language adapter is unavailable. The
  parser follows stable Rust, so a changed file using nightly-only syntax it
  cannot parse (guard patterns, never patterns) also makes the run partial.
  With `--json`, every pre-report, post-argv-parse `check` failure — the analysis errors
  above, an unreadable config or suppression policy, a git timeout, or any
  other failure the command can produce — also writes a machine-readable
  refusal document to stdout naming the failure; the exit stays `2` and the
  human prose stays on stderr. The same envelope covers the other `--json`
  commands (#7331): `diff --json`, `rerun --json`, `context` (which emits
  JSON only), `agent brief --json`, and `agent packet --json` each write the
  shared refusal shape keyed with their own `schema_version` (rerun
  `ripr-targeted-rerun-v1`, context `1.1`, diff `0.1` and agent brief
  `0.2`, agent packet `0.5`; an unknown or policy-withheld `agent packet --seam-id`
  is the one typed refusal among these and exits `3`, see above), and `mode`
  appears only on commands that accept `--mode`.
  A fresh `context` run preserves the check producer's typed failure and
  recovery route for both committed and working-tree analysis; an invalid
  base therefore names `base_unresolvable`, not the generic `analysis_failed`.
  For `check`, the machine-readable formats also carry their own refusal
  document on stdout (#7332): SARIF renders a schema-valid run whose only
  signal is a tool-configuration notification, GitHub renders one workflow
  error annotation, `badge-json` renders the badge family's degraded-state
  convention (`status: "warn"`, `color: "lightgrey"`, zeroed counts,
  `message: "refused: <identity>"`, repair route in the first warning,
  `analysis_outcome: null`; no `run_status` field), and
  `repo-exposure-json` and `agent-seam-packets-json` render their format's
  refused envelope (zeroed counts, `run_status: "refused"`), and `agent`
  renders its refused `stop=` / `next=` / `verify=refused` record (#14452;
  a timed run's bounded retry rides `next=`). Every other machine format
  (`json-terse`, `check-findings-json`, `repo-sarif`, the Shields and
  `badge-plus-*` / `repo-badge-*` badges, `repo-seams-json`,
  `repo-exposure-summary-json`) prints its own refusal document too (#14499);
  docs/OUTPUT_SCHEMA.md lists each shape. The prose formats (`human`,
  `human-full`, `repo-seams-md`, `repo-exposure-md`) keep stdout empty and
  the diagnostic on stderr. Usage-class errors include argv errors and
  `context`/`explain` selector misses or ambiguity; their guidance and retry
  listing stay on stderr (RIPR-SPEC-0003). Under an explicit JSON request
  (`--json` or a JSON `--format`) these covered classes also write a minimal
  `cli_refusal` document to stdout (#11584, #6834 decision): an unknown
  command, an unknown flag or stray positional, an unrecognized value
  rejected by the CLI's shared unknown-value builder, `explain --format
  json`, a value flag missing its value or given an empty one (#11979,
  #14859), a required flag left out (#14877), two flags that cannot be used
  together (#14925; `check` handles its own: a diff-source conflict such as
  `--worktree --committed` writes its refusal envelope with `analysis_failed`
  under `--json`, and conflicting output formats leave stdout empty), a
  malformed number caught by the CLI's shared numeric readers (#11979), a
  `context` selector
  miss or ambiguity, an argv-named input that cannot be used (`receipt check`
  receipt or `--ledger`, `cache status --root`, and a missing or
  non-directory `--root` on `agent card|start|stub|status|review-summary|repair|receipt`,
  `swarm ingest|queue`, `feedback export|record`, `repair`, `continue`, `status`
  and `pilot --format json` (#17754): code `input_unusable`), and a
  malformed `agent status --attempt` ID (`invalid_value`, #15260). The document carries
  `schema_version`, `tool`, `status: "refused"` and
  `error {code, message, token?, next}`. Exit code and stderr are
  unchanged, and without a JSON request stdout stays empty. Other argv
  errors keep empty stdout even under a JSON request: required-flag
  refusals not yet typed (including those #14076 is rewording), a value
  rejected by a command's own parser rather than the shared readers, conflicting flags not yet typed, and a value rejected outside the shared builder
  (for example a gate mode); see `docs/OUTPUT_SCHEMA.md`.
  Fresh selector misses also retain producer-owned language limitations for
  that run, with the configured-off or unavailable-binary recovery. These
  describe analysis scope rather than prove why the selector missed;
  recorded `--from` lookups do not invent ambient language facts (#10720).
  [docs/OUTPUT_SCHEMA.md](OUTPUT_SCHEMA.md) documents the refusal
  shape and its `schema_version`.
- **User error**: unknown command, missing required argument, or invalid
  config.
- **Verification root failure**: `ripr agent verify-execute --json` with a
  missing root or a file root retains exit `2` and the root recovery diagnostic.
  It also emits the existing schema `1` `verification_wrong_root` response on
  stdout with `executed: false` and `result_committed: false`. No packet runs
  and no result is written. This is distinct from a packet path-policy refusal,
  which retains typed-refusal exit `3`.
- **Gate `--root` refusal**: `ripr gate evaluate --root <path>` that is
  missing or not a directory is an argv-level usage refusal: it exits `2`,
  names the root, and does not write `gate-decision.{json,md}`. Evaluation
  does not start. This is distinct from a completed `config_error` decision
  (also exit `2`), which still writes the report before returning.
- **Unusable report input**: `ripr reports gap-ledger` with a source that
  is readable but not valid JSON, not that source kind's shape, or a
  producer refusal (`downstream_consumable: false`, nothing analyzed;
  #14434); and
  `ripr policy readiness` with a supplied input that is missing, unreadable,
  not a JSON object, or empty, a baseline delta, waiver aging, suppression
  health or previous readiness input whose `kind` names another report, or a
  gate decision without `status` and `summary`, exit `2` and name the input
  (the flag for gap-ledger, the input label such as `gate_decision` for
  readiness), path and cause on stderr. Calibration and repo-config inputs
  get only the object and non-empty checks. The `blocked` ledger or
  `config_error` readiness report is still written first, so it replaces an
  earlier report at `--out` instead of leaving a stale one for a later step
  to read (#14311). `ripr gate evaluate --gap-ledger` refuses that `blocked`
  ledger as a `config_error` (exit `2`) rather than reading it as zero gaps
  (#19575).
  The same holds for any input file named explicitly on `reports
  ts-limitations|ts-false-actionable`, `coverage-grip frontier`, `policy
  operations|promote|preview-promote|waiver-aging|suppression-health`,
  `annotations --comments`, `pr-summary --baseline`, `baseline diff`,
  `zero status --baseline|--delta`, `first-action --pr-guidance` and
  `assistant-loop proof --pr-guidance|--agent-packet|--before` that is
  missing, unreadable or (for the baseline and zero-status JSON inputs and an
  explicit `--manifest` with suppression-health `config_error` findings) not
  usable: stderr names the flag, the path and what to pass, and the command
  exits `2`. Where a usable report can still be produced it is written
  first; a missing or unreadable `reports ts-*` input refuses before any
  write. Other optional inputs of `zero status` and `first-action` stay
  tolerant. An absent default path stays a quiet skip, and `gate
  evaluate|check` echoes unavailable optional inputs on stderr without
  changing its exit code (#15254).
- **Internal error**: a panic occurred (with a `ripr: internal error` message).
- **Closed output pipe**: the reader of stdout went away early (for example
  `ripr doctor | head`). ripr stops quietly with `2`, not `0`, because its
  output was cut short; it never turns a would-be `3` into a pass. Output
  small enough to be written in full before the reader closes never meets
  the closed pipe, so that run keeps its own exit code.
- **Failed stdout write**: stdout failed for another reason (a full disk
  behind a redirect, `ripr --version > /dev/full`). ripr prints
  `ripr: write to stdout failed: <cause>` with a next step, no backtrace and
  no internal-error wording, and exits `2` because the output is incomplete
  (#15369). On Unix, Rust's standard library runtime reopens a closed fd 1
  (`>&-`) onto `/dev/null` before `main` runs, so a closed stdout descriptor
  behaves like `> /dev/null` (exit `0`) rather than a write error; a closed
  pipe reader (`| head`) or a failing destination (`> /dev/full`, or an
  invalid Windows stdout handle) still exits `2` as above.

## When you see exit code 3

- **Gate failure**: `ripr gate` with evaluator flags, `ripr gate evaluate`,
  or `ripr gate check` evaluated
  successfully and blocked the PR; the full report was still written to
  `--out`. `ripr reports ci-packet` passes that exit through when the gate
  blocked and no other required step failed.
- **Doctor findings**: `ripr doctor` completed its diagnosis and at least
  one check failed; the full report was already written (human screen or
  `--json` document) and stderr names `doctor found issues` (#5102). A
  usage error or a failure before a report exists stays exit `2`.
- **Refusal**: `ripr agent verify-execute` declined the packet (for
  example `verification_rejected_policy` or `verification_wrong_root`) and
  rendered the refusal JSON on stdout; `ripr agent repair --phase
  after` refused with a named cause after selecting its attempt — a diverged
  HEAD, drifted analysis inputs, a no-movement verify refusal, a replaced
  trust-binding manifest, or a receipt refused on trusted-surface grounds
  (tracked content differs from the attempt's before-phase head outside the
  allowed test surface; the recovery narration names the commit-first route,
  #5262) — with the cause named on stderr, the refusal recorded on the
  attempt (the trusted-surface refusal is recorded beside the finished
  attempt's after verdict), and, with `--json`, one JSON document on stdout
  (the `repair_after_refusal` document naming the cause and recovery when the
  refusal came before the verify render, otherwise the bare agent verify
  document — the trusted-surface refusal always fires after the verify
  render). Without `--json` stdout stays empty on a refusal and stderr
  carries the cause and recovery. Operational errors after attempt selection (an unreadable
  retained packet or manifest, a failed artifact write) still exit `2`.
- **Typed verify refusal**: standalone `ripr agent verify` refused the pair
  for drifted analysis inputs (`analysis input identities differ`) or no
  repository movement between the artifacts — the same named refusals the
  repair after phase maps to `3`. This is the one exit-`3` path whose stdout
  stays empty: `agent verify`'s stdout is the verify artifact (the packet's
  `next` loop redirects it into `agent-verify.json`), and a rejected verify
  renders nothing to it (RIPR-SPEC-0134). The named cause is on stderr.
  Other verify rejections (unreadable or invalid artifacts, lineage or
  metadata mismatches) exit `2`.
- **Agent stub refusal**: `ripr agent stub` found the gap but will not write
  a stub for it (a side-effect or call-presence change, a changed field of a
  struct the owner does not return directly, an async, unsafe, or generic
  owner, an impl with type or const generics, an impl local to a function
  body or `const` block, an owner behind a cfg in its own file that a plain
  `cargo test` build may not enable, no return value, an out-of-line test module, or
  inline test modules that are all gated by more than `cfg(test)`), or the
  `--at` path names a language the Rust-only generator does not support
  (`unsupported_language`, exit `3`; a `.py` or `.ts` path prints `stub
  generation supports Rust files only`: follow any check-provided test
  guidance, edit and run the test by hand, then refresh the finding), or the selector names no
  reported gap (`seam_not_found`), or the `--at` line has no stubbable gap of
  its own and `--nearest` was not passed (`no_gap_at_line`, #11978), or the location selector
  matches several files or tied disjoint seams (`selector_ambiguous`: choose
  a specific path or one of the suggested seam IDs), or a single related
  test already reaches the changed predicate boundary and only its assertion
  is weak (`existing_test_weak_oracle`, #10683: strengthen that named test's
  assertion instead of adding a second test). Several inline test modules are not a
  refusal: among those gated by plain `cfg(test)`, the stub goes into the
  one that already names the owner, else the nearest one after it, else the
  nearest one before it. The named reason is on stderr; under `--json` a
  `rust_test_stub` schema `0.5` `state: refused` envelope is the stdout
  document. A failed read, analysis, or `--write` stays exit `2`.
- **Typed agent card refusal**: `ripr agent card` reached a deliberate named
  refusal of the default handoff — the seam id names no seam
  (`seam_not_found`: re-list seams or correct the id), the seam's grip class
  is policy-omitted (`policy_omitted`: check the `agent brief` policy config;
  re-listing cannot fix it), the witness analysis produced no witness
  (`witness_unavailable`: rerun the analysis or pick another seam), no
  admitted evidence names a portable workspace identity
  (`identity_unnameable`: retrieve the full packet instead), or the card
  builder, route gate, or budget refused to mint the card
  (`budget_overflow`: fall back to the canonical packet). With `--json` the
  versioned `agent_card_refusal` envelope (`schema_version` `0.1`) renders
  on stdout with the typed `error.kind`, `seam_id`, verbatim `message`, and
  `remedy_route`, and the prose rendering stays on stderr. Without `--json`
  stdout stays empty and stderr carries the prose rendering only. The kinds are
  closed and pinned by `cargo xtask check-output-contracts`
  (RIPR-SPEC-0202). Operational failures of the command (an unreadable
  config, a failed git probe, a detail-source serialization failure) still
  exit `2`.
- **Task-first repair façade refusal**: `ripr repair` refused a start
  without writing a success document. The named causes are: an explicit
  item that names no seam, a `ripr check` finding ID, or a gap ID that
  names several seams; no repair-eligible seam under the selected root
  (honest setup or limitation prose, including when no seams are
  visible); several eligible seams, or a start the selector will not
  bind, so no item is selected (the canonical next-action block and a
  retry command); and a card render that fails after the before phase
  already published an attempt (#7032). In every case stderr names the
  cause. Stdout stays empty, except that under `--json` each typed
  refusal above (not the card failure) also writes its `cli_refusal`
  document (#14931). The post-publication card path is a
  deliberate asymmetry with `ripr agent card`: even an operational card
  failure is remapped to exit `3` because the attempt exists, and
  recovery inspects or continues that same attempt
  (`ripr status --attempt` / `ripr continue --attempt`) rather than
  implying no start happened. A truncated seam inventory still exits
  `2`, because the command could not select from a complete list.
- **Task-first continue façade refusal**: `ripr continue` refused to
  claim completion. The named causes are: an attempt that ended without
  a receipt (`stale`, `failed`, or `incomparable`); an attempt whose
  finished state a compliant receipt does not confirm (unissued,
  unavailable, or compatibility-only); no current attempt under the
  selected root; and several current attempts, so none is selected (a
  bounded list and a retry command). Stderr carries the cause and, for an
  ended attempt, the status facts. Under `--json` stdout carries the
  `cli_refusal` document with the reason `code` and `disposition` (#14931);
  without it stdout stays empty. A continue that
  has selected a current attempt then follows the same
  `ripr agent repair --phase after` refusals above.

- **Typed reason codes for `repair` and `continue` (#11597)**: beside the
  unchanged prose, the `ripr repair` / `ripr continue` refusals listed in the
  table below (and the matching `ripr agent repair` phases at the sites that
  assign a code, and the two status spellings for the unanchored discovery
  gate #12417) write one stderr line, after the plain-words prose (#12193),
  `ripr: refusal code=<code> disposition=<disposition>`, so a script
  switches on the state instead of parsing prose. Under `--json`, the
  `ripr repair`, `ripr continue` and `ripr status` refusals that write this
  line at exit `3` before any check runs also write the `cli_refusal`
  document on stdout, with the same `code` and a `disposition` field
  (#14931); see `docs/OUTPUT_SCHEMA.md`. `disposition` is
  `retryable` (the same attempt proceeds after the stated action),
  `terminal` (the attempt is over; start a fresh `ripr repair`),
  `needs_selection` (name one of several), or `not_started` (nothing
  started). The codes are closed. Operational errors (a store or argument error on a shared
  `agent repair` path) exit `2` with prose only and no code line. Some
  existing refusals still exit `3` without a code line (for example
  `agent repair --phase before` on an unknown or policy-withheld seam). The
  table is the covered set, not a claim over every error path. The two
  not-started start holds (`start_refused_uncommitted_target`,
  `build_output_not_ignored`) share one stderr shape: the plain reason, one
  `next:` line naming the recovery, then the `refusal code=` line last:

  | code | exit | disposition | state |
  |---|---|---|---|
  | `item_names_no_seam` | 3 | `not_started` | `repair <item>` names no current seam |
  | `item_names_several_seams` | 3 | `needs_selection` | the item names several seams |
  | `seam_not_repair_eligible` | 3 | `not_started` | the one seam named is not repair-eligible; also `agent repair --gap-id ... --phase before` on a gap whose repair packet is not ready (no bounded repair route and verify command, several findings sharing the gap id, or a static-limited finding). It prints the `cli_refusal` document under `--json`; a stale gap id, an unresolvable `--base`, an incomplete analysis and a dirty premise on that path keep exit `2` (#19533) |
  | `no_eligible_seam` | 3 | `not_started` | bare `repair`: no seam is eligible |
  | `several_eligible_seams` | 3 | `needs_selection` | bare `repair`: choose from the printed list |
  | `repair_needs_item` | 3 | `needs_selection` | bare `repair` binds no seam by itself |
  | `start_refused_uncommitted_target` | 3 | `not_started` | the focused test file has uncommitted changes; `agent repair --phase before` keeps exit `2` with the same lines |
  | `start_refused_dirty_premise` | 3 | `not_started` | tracked files outside the repair's allowed edit surface (usually production source, or a test file other than the focused one) have uncommitted changes; commit or restore them, then rerun the printed start. `agent repair --phase before` keeps exit `2` with the same lines (#15265) |
  | `build_output_not_ignored` | 3 | `not_started` | Cargo's build directory is not Git-ignored, so a Rust repair cannot start; `agent repair --phase before` keeps exit `2` with the same lines. Only the admission and pre-write checks are this typed hold: an ignore flip found later, at attempt publication, is an operational failure (exit `2`, no code line) that warns shared workflow files may already have been rewritten |
  | `no_test_route` | 2 | `not_started` | no test file or module ripr can safely edit |
  | `awaiting_edit` | 3 | `retryable` | `continue`: edit the focused test, then rerun |
  | `retry_budget_exhausted` | 3 | `terminal` | `continue`: the retry budget is spent |
  | `no_current_attempt` | 3 | `not_started` | `continue`: no attempt to continue |
  | `attempt_baseline_blocked` | 3 | `not_started` | `continue`: the retained before baseline is ambiguous or unavailable; no after phase ran; inspect the shared status and its admitted recovery |
  | `unanchored_root` | 3 | `not_started` | no workspace, package or Git repository anchors the current directory, so the repair spellings answer nothing there; an explicit `--root` skips the discovery gate (#12417) |
  | `subdirectory_root` | 3 | `not_started` | the root is below the Git top-level, where a repair attempt cannot start; rerun from the Git top-level (#15488) |
  | `ambiguous_attempts` | 3 | `needs_selection` | `continue`: pass `--attempt` |
  | `attempt_ended_without_receipt` | 3 | `terminal` | the attempt failed, went stale, or is incomparable |
  | `attempt_completion_unconfirmed` | 3 | `terminal` | finished, but no compliant receipt confirms it |
  | `edit_cage_violation` | 2 | `terminal` | the edit cage rejected the edit |
  | `attempt_stale` | 2 | `terminal` | the cage rejected the edit and HEAD had moved after the repair started |
  | `attempt_incomparable` | 2 | `terminal` | the cage could not compare the files |

  A repeated `ripr continue` after a confirmed-complete attempt prints a
  short already-complete summary (the receipt, the next `ripr repair`, and
  the `ripr status --attempt` command for the full page; `--json` prints
  the attempt's status document) and exits `0`: with `--attempt`,
  or without it when the newest attempt (the only one with the latest
  creation time) is the confirmed-complete one and no prepared or
  trust-bound attempt remains. A cage violation is exit `2` and terminal;
  a missing focused edit is exit `3` and retryable.

These are findings- and policy-driven exits, not operational failures; a
monitoring system should page on `2`, not on `3`.

Some refusals still exit `2` because the command could not do what was asked:
`ripr receipt check` when the receipt is orphaned or its gap does not match
the ledger (the verdict is in the `--json` document), when a named `--ledger`
cannot be read, or when `--gap` names a different gap than the receipt;
`ripr agent receipt` when the attempt is not receipt-ready; `ripr agent
repair --phase verify` without its explicit authorization or on a moved
tree; and a repair `--phase after` whose edit cage recorded a violation.

`ripr agent receipt` also exits `2` if the root `ripr.toml` is present
but unreadable as a regular UTF-8 file of at most 2 MiB. If absent, the
receipt records a null configuration fingerprint.

## `ripr doctor` exit codes

`ripr doctor` uses the same contract: `0` when all checks pass, `3` when
the diagnosis completed and any check failed (including missing language
runtimes that are enabled in the effective configuration), and `2` only
when the run could not complete — a usage error (no check ran) or an
operational failure before a report exists (#5102). Both the human and
`--json` surfaces use this mapping; the report is written before exit `3`.

The `Cargo.toml` check applies only when Rust is in scope for the root:
Rust is enabled and either a Cargo.toml is found at the selected root, an
ancestor Cargo project bounded by git, or nested in this tree; Rust markers
(`.rs` files) are detected at the selected root; or no other language is
detected or enabled. A Python-only or TypeScript-only root with no nested
or ancestor Cargo.toml reports `cargo_toml` as `skipped` with the reason.
The analysis profile also skips `cargo` and `rustc`; `--profile source-build`
still probes those tools and can exit `3` if they are missing.
A Cargo.toml at the selected root, an
ancestor Cargo project bounded by git, or a nested Cargo.toml in this tree
(for example `rust/Cargo.toml` at a polyglot git root that also has
`package.json`) passes `cargo_toml`.
A root with Rust sources but no Cargo.toml anywhere in that bounded search,
and an empty root under the Rust-only default, still fail on a missing
manifest.

The toolchain checks depend on the profile. Under the default `analysis`
profile, a missing `cargo` or `rustc`, or a workspace `rustc` older than
RIPR's build MSRV, is reported as `advisory` and does not change the exit
code: the installed binary can still analyze the workspace. A missing `cargo`
still withholds evidence that reads `cargo metadata`. Under
`--profile source-build`, the same conditions are failures and exit `3`. A
missing cargo or rustc names an install route on the failing check; an older
rustc still names `rustup update stable`. Enabled language runtimes stay
visible but do not decide that profile's exit.

## CI integration

The GitHub Actions workflow that `ripr init --ci github` generates runs its
whole analysis in one step, and the step does not swallow its exit code:

```yaml
      - name: Run RIPR
        env:
          RIPR_CACHE_DIR: ${{ runner.temp }}/ripr-cache
        run: ripr reports ci-packet --root .
```

If `GITHUB_EVENT_PATH` points to a non-regular file or a file over 256 MiB,
`ripr reports ci-packet` exits `2` before running any step or writing a packet.
An absent path setting is allowed. A missing event file or malformed JSON
still triggers an advisory message when the gate labels step runs.

`ripr reports ci-packet` runs the pilot, the pull request diff capture, the
PR guidance, the comment plan, the SARIF and badge renders, the gate, the
ledgers, start-here, the report index, and the changed-line annotations,
each as a log group named after the step it replaced ([docs/CI.md](CI.md)
keeps the full recipe). Advisory steps log a failure and continue. The diff
capture and the gate evaluation are required, so a failed diff capture,
gate evaluation, or blocking-mode producer makes the command exit `2` after
the rest of the packet is written: the step fails instead of passing on an
incomplete analysis, and the later `always()` steps still upload the
artifacts and the step summary. A gate that evaluated and blocked, with no
other required step failing, makes the packet exit `3`, the same decision
exit `ripr gate evaluate` uses, so a blocked pull request is not reported as
a could-not-complete failure. Any other required failure keeps the packet at
`2` even when the gate also blocked.

The exit code reaches the merge gate through `RIPR_GATE_MODE`, not through
a check step. The generated job carries
`continue-on-error: ${{ vars.RIPR_GATE_MODE == '' || vars.RIPR_GATE_MODE == 'visible-only' }}`:
empty (the default, advisory) or `visible-only` never fails the job;
`acknowledgeable`, `baseline-check`, or `calibrated-gate` fails the job on
a nonzero step exit. `ripr check` is advisory here as everywhere: it exits
`0` whether or not it found gaps. When `RIPR_GATE_MODE` is set, the packet
evaluates the gate, and `ripr gate evaluate` exits `3` when it blocks and
`2` on a `config_error`; those completed decisions still write
`gate-decision.{json,md}`. A `--root` that is missing or not a directory is
argv-level exit `2`, names the root, and writes no report. `ripr gate evaluate`
treats an incomplete, partial, or unsupported
analysis outcome as a `config_error` in every mode, so a gate never passes
on a partial denominator.

## Standalone Unix check interruption (#7618)

For ordinary single-output `ripr check` with live Git or a resolved regular
`--diff` file, first SIGINT requests existing cooperative cancellation during
analysis. The existing child owner settles/reaps the managed exporter before
returning where supported. Exit 130 and stderr explain how to rerun; cancellation
is not a partial successful report or fail-soft producer degradation. Confirmed
settlement discards only the current unpublished packet. Cleanup blockers or
unconfirmed settlement retain named staging; prior packets and user data survive.
The next invocation uses fresh staging and never consumes that retained partial.

Stdin (`--diff -`), FIFO/nonregular/unresolved inputs, `--output-dir`,
`--write-artifact`, and `--gap-ledger` retain native SIGINT. Their blocking I/O or
separate publication paths are outside cooperative single-output qualification.
The artifact flags converted under #19227 refuse a path that is not a regular
file before opening it, so such a path cannot block them; the `--diff` family
keeps the FIFO form, because a process substitution is a FIFO by design. After
analysis/rendering, stdout publication switches to native interruption;
streamed bytes cannot be retracted. A second analysis SIGINT also permits native
termination if I/O or cleanup stalls. Forced termination does not establish
reaping or staging cleanup.

Existing library `ripr::cli::run` preserves caller-owned signal policy. The binary
opts into `run_with_interrupt_handling`, a once-per-process standalone entry whose
signal actions last until process exit. `CommandError::Interrupted(String)` adds
an exhaustive-match arm; use it or `message()`/`exit_code()`. This recorded but
unendorsed API migration is for the upcoming 0.11.0 minor, not a 0.11.x patch.
Native execution evidence is Linux x86_64 with explicitly trusted single-process
fixture exporters. macOS/Windows runtime, arbitrary descendants, hostile path
replacement and real perllsp compatibility remain unqualified.
