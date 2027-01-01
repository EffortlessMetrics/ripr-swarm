# RIPR-SPEC-0127: LSP Diagnostic Code Catalog

Status: accepted

Owner: product / swarm

Created: 2026-07-18

Linked issues:

- #1662
- #11253
- #11666

## Problem

RIPR LSP diagnostics already carry a stable `source = "ripr"` and a `code`
value, but the code contract is not yet a governed interface. The finding,
seam, and gap diagnostic families each build their `code` string with an
inline `format!` at the emission site in `crates/ripr/src/lsp/diagnostics.rs`.
There is no single registry that lists every emitted code, so nothing
mechanically checks that every emitted code is a known code or that an unknown
code cannot be emitted.

This is slice A of #1662 plus the first #4675 / PR C slice. Slice A
establishes the typed registry and current-code inventory. The first PR C
slice adds producer-owned recovery, actionability, and profile metadata to
each catalogued code. It does not add per-code documentation,
`codeDescription` URIs, or a renderer migration — those remain later slices
of #1662.

## Behavior

A single governed catalog (`crates/ripr/src/lsp/diagnostic_catalog.rs`) owns
the closed set of stable `code` values a RIPR diagnostic may carry. The message
text is presentation; the catalog owns the stable identity of the code.

Three families of code are inventoried and each is built by one catalog
constructor that is the single source of truth for that family:

- finding codes: the verbatim `ExposureClass` label (`exposed`,
  `weakly_exposed`, `reachable_unrevealed`, `no_static_path`,
  `infection_unknown`, `propagation_unknown`, `static_unknown`);
- seam codes: `ripr-seam-{class}` for every `SeamGripClass`, snake to kebab;
- gap codes: `ripr-gap-{kind}` for every known `GapRecord.kind`;
- scope-limitation codes (#2299): workspace-scoped guard disclosures,
  currently `ripr-scope-diff-oversized` — the single warning emitted when
  the fail-closed diff-scope guard converts to a limited snapshot.
- delivery-limitation codes: `ripr-diagnostic-budget-omitted` (#2596) names
  current diagnostics withheld by the passive push budget;
  `ripr-diagnostic-quarantine-withdrawn` (#7771) names a dirty-buffer
  document whose saved-state diagnostics were withdrawn. It is a Hint when the
  next save or analysis resolves it by itself, so ordinary typing adds no entry
  to a Problems list, and Information when the user has to act
  (`invalid_incremental_change`, `document_store_limit_reached`,
  `no_analyzed_saved_content`, `outside_analyzed_root`);
  `ripr-diagnostic-analysis-pending` (#7774) names a workspace no analysis
  snapshot exists for yet, served on both pull paths in place of an empty
  report that would claim a clean workspace. It is a Hint while an attempt is
  queued or running and Information otherwise;
  `ripr-diagnostic-analysis-failed` (#17006) is the same marker, with the
  same catalog metadata, once the latest attempt failed (and the withdrawal
  marker after a failure), so a client filtering by code can tell "has not
  run yet" from "failed";
  `ripr-diagnostic-language-not-analyzed` (#10715) names a changed file whose
  language adapter is not enabled, so an empty list for it is not a clean
  result (served for every document of that language when the producer's file sample is incomplete);
  the same code also marks (#11799, #13371) a changed Rust file with a syntax
  or nesting error or non-UTF-8 source, a Python file with a syntax error, or a
  TypeScript/JavaScript file with a parse error, that the language adapter
  recorded as a per-file parse failure (`data.kind` `file_parse_failed`), with
  the limitation's own next step. Finding diagnostics located in that file are
  withheld (#13374), including repair headlines and missing-check suffixes;
  raw findings remain available for inspection. Profile-withheld hints are
  also omitted: switching to full cannot recover parse-failed rows. Other
  per-file failures, other `language_scope_unsupported` limitations (read
  refusals, non-UTF-8 TypeScript or Python files), read-limit refusals and
  absent-from-worktree files are not marked. At most 50 such files are marked
  and the cut is silent; `ripr/analysisStatus` carries every limitation;
  `ripr-diagnostic-empty-scope` (#13441; its own code since #17338, when it
  stopped sharing `ripr-diagnostic-language-not-analyzed`, whose cause was
  wrong for an analyzed language with an empty diff) marks every in-root
  document of a snapshot whose
  outcome is an empty scope (`no_scope`, `no_changed_lines`,
  `no_behavioral_candidates`) and which holds no finding, gap row or stored
  diagnostic (`data.kind` `empty_scope`). With no base requested and a
  `no_scope` run that changed no file, its sentence names the default base the
  run used and says the saved diff against it changes no file ripr reads. It
  is a Hint served
  at serve time, because it sits on every open file of a clean checkout (never
  a Warning, never stored in a batch, so there is no
  anchor file to invent): no changed behavior was found in the analyzed
  scope, this is a static advisory, not an all-clear and not runtime
  evidence, with the set-a-base route. It carries no finding identity, repair
  data or actionability, is absent whenever the snapshot has any row, is
  withdrawn by the next snapshot that has rows, and keeps a stable document
  result id across unchanged refreshes. Push delivery publishes it when
  the marker state changes (re-served to other open documents, cleared from
  quarantined open documents when it is withdrawn), once when a document is
  opened after the snapshot committed, and retracts it when a document is
  closed or the workspace root changes or the session shuts down; the
  `ripr-diagnostic-language-not-analyzed` code with the same serve-time
  lifecycle also marks (#13562) every in-root
  document of a snapshot whose outcome is incomplete (`partial_with_limitations`,
  `unsupported_input`, `analysis_failed`) and which holds no finding, gap row
  or stored diagnostic (`data.kind` `incomplete_analysis`), so an incomplete
  run with no row, such as a `diff_scope_oversized`, `malformed_diff` or
  `combined_hunk_unsupported` limitation, does not read as an all-clear. Its
  text is the typed outcome's own limitation wording (plain labels and
  producer-owned recovery text, at most three limitations named and the rest
  counted), a static advisory and not runtime evidence; it never stacks on
  the empty-scope marker or on a stored per-file marker;
  `ripr-diagnostic-untracked-file` (#20388) is the Information marker on an
  open document Git reports as untracked and not ignored, when an enabled
  adapter would analyze it (`data.kind` `untracked_file`, `data.path`): its own
  lines are not in the working-tree diff. It is served, never stored, never
  shares a document with a finding or a scope marker, and does not mark the
  document as analyzed. A document paused only because it has no analyzed saved
  content shows it instead of the pause marker;
  `ripr-diagnostic-preview-withheld` (#11296) is the Hint on a file whose
  preview-language findings the actionable profile withheld, or (#11798) any
  other gap-class finding it withheld, outside the
  delivery budget. For a preview-language file (#13442) the same code also
  marks each withheld changed line with a passive Hint row
  (`data.kind` `preview_finding_withheld`, message `... not an actionable
  gap`) that names the static class and the owner or changed expression.
  Rows are one per distinct line (findings on the same line aggregate into
  one row naming their count and classes). The marker is anchored on the
  file's first withheld finding, so the row for that line would share its
  range; it is folded into the marker instead (#15315): one Hint per range,
  whose text appends `This line: ...` and whose `data.line` carries the row's
  class, classes and count, and the folded row spends no cap slot. Markers plus rows together never
  exceed the 50 cap (markers are reserved first; rows beyond the remaining cap
  are silent apart from the marker count), are absent in the `full` profile, never use Warning severity, and carry no
  finding id, repair, witness, or `preview_actionability` data.
  These are not analyzer findings or actionable repairs.

The quarantine-withdrawn marker names its cause through `data.reason`, the
hover and log text, and the workspace-status `staleness_reason`. A buffer
that equals the recorded saved content which the committed snapshot did not
analyze (the file was saved, or rewritten on disk and reloaded into the
buffer, after the last analysis) is `saved_content_not_yet_analyzed`
(#15316), not `buffer_diverges_from_analyzed_saved_content`: its text says
the saved file changed since ripr last analyzed it and its recovery
(`data.recovery` `await_analysis_or_refresh`) is the next analysis or
`ripr.refresh`, never "save the file". A reloaded external rewrite registers
its buffer change and the implied save as one step, so a push client
receives one withdrawal marker for that document version. When a
`didOpen` is refused because the store-wide open-document or retained-text
limit was reached (#11666), the document is held as an unknown-authority
placeholder with empty text and the reason is `document_store_limit_reached`,
not `invalid_incremental_change`: the text says the editor buffer was not
tracked because the open-document limit was reached, with the recovery of
closing other open files and reopening this one (`data.recovery`
`close_other_documents_then_reopen`). The placeholder stays fail-closed (no
line-local diagnostics, no restored authority from a save without client text
or from a replacement past either limit), so the reason changes disclosure
only and never relaxes withdrawal. A healthy document's client-provided
`didSave` text is retained text too: when it would exceed the retained-text
limit it is not adopted (neither the text nor its digest), and the document
loses buffer authority under the same `document_store_limit_reached` reason,
as an over-limit full-replacement `didChange` does. Placeholders are bounded as
well (4,096). A refused URI beyond that bound is not stored at all; instead the
store withdraws every URI that has no stored state under
`document_store_limit_reached` (push publication, document and workspace pull,
hover, lens and actions all read the same accessor), so an untracked buffer is
never served line-local diagnostics. This is deliberately over-broad: a
never-opened URI reads as withdrawn too while the latch is set, and closed or
never-opened workspace files in the workspace pull are likewise withdrawn as
`document_store_limit_reached`. Closing documents, even all of them, does not
clear it, because untracked buffers may still be open in the client. Neither
does a root transition, which keeps the open documents and the client's
untracked buffers. Only shutdown clears it, so within a session recovery
requires a server restart. A document already quarantined under another
reason that then loses authority to the store limit refreshes its marker to
the new reason without repeating the once-per-episode disclosure. This is a
static delivery limitation, not a finding, repair, or runtime outcome.

An open document whose file a watched-file event reported deleted, and which
was gone from disk when the event was handled (#20452), is disclosed with the
reason `file_deleted_on_disk`: the text says the file no longer exists on disk
and the recovery (`data.recovery` `restore_file`) is restoring it or closing
the editor. The reason lifts when the file is seen on disk again or the client
saves the buffer. A push client with no later publish for the URI receives an
empty list, both when the refresh commits without the file and when the
document closes.

A never-saved document whose path lies outside the session's effective
analyzed root (#15462) is disclosed with the reason `outside_analyzed_root`
instead of `no_analyzed_saved_content`, because saving it can never give it
analyzed saved content in this session. The text names the analyzed root and
the recovery of opening that file's repository in its own editor window or
session (`data.recovery` `open_repository_in_own_session`). The mapping happens
at serve time over the stored reason, so push and pull markers, hover, the log
line and the workspace-status `staleness_reason` agree; without an effective
root it fails closed to the stored reason. It changes disclosure only and
never relaxes withdrawal.

Each catalog entry carries the code identity used today: the stable `code` and
the deprecated `aliases` that still resolve to it. Compatibility aliases are
added only where current output already requires them; none are required today.
Per-code human title, summary, category, and documentation remain later
metadata.

The first #4675 slice also records closed producer-owned metadata on every
entry:

```text
actionability          default FixInstructionState (#1663)
recovery_kinds         inspect / open / retry / refresh / setup / verify / repair
unavailable_reason     typed when recovery_kinds is empty
default_visibility     actionable_and_full / full_only / always
severity_source        advisory_policy / severity_config / delivery_limitation
default_severity       warning / information / hint
preconditions          current_snapshot and/or completed_result
non_claims             honesty bounds; never runtime proof or repair authority
```

`resolve(code)` and `metadata_for(code)` return that record. Client capability
may omit optional presentation (`CatalogClientView`); it cannot change
actionability, recovery, visibility, or severity source. Instance witness
state may weaken the catalog default through `join_instruction_state` (stale
and unavailable are instance-only). A requested recovery kind that is not
catalogued stays typed unavailable — renderers must not guess a command.

Named fixture families earn the following defaults:

| Family | Representative codes | Default actionability | Recovery |
| --- | --- | --- | --- |
| actionable | `weakly_exposed`, `ripr-gap-MissingBoundaryAssertion` | `fix_site_ready` | `open_fix_site`, `inspect_evidence` |
| inspect-only | `exposed`, `ripr-seam-strongly-gripped` | `inspect_only` | `inspect_evidence` |
| static-limited | `static_unknown`, `ripr-gap-StaticLimitation` | `static_limitation` | typed `no_bounded_action` |
| stale | any `current_snapshot` code + stale witness | join → `stale` | catalog kinds unchanged; instance freshness fails |
| no-snapshot | `ripr-diagnostic-analysis-pending` | `inspect_only` | `refresh_analysis`, `repair_configuration`, `select_workspace_root` |
| failed attempt | `ripr-diagnostic-analysis-failed` | `inspect_only` | same kinds as the pending code |
| wrong-root | same pending code | `inspect_only` | `select_workspace_root` is allowed, not invented |
| unsupported | `ripr-diagnostic-language-not-analyzed` | `inspect_only` | typed `no_bounded_action` |
| empty scope | `ripr-diagnostic-empty-scope` | `inspect_only` | `repair_configuration`, `refresh_analysis` |
| open untracked file | `ripr-diagnostic-untracked-file` | `inspect_only` | `refresh_analysis` |
| overflowed | `ripr-scope-diff-oversized`, `ripr-diagnostic-budget-omitted` | `inspect_only` | `retrieve_overflow` |

The emitted diagnostic wire `code` strings stay byte-identical. This slice
does not attach the new fields to LSP `data`, change CLI/JSON/SARIF
rendering, or migrate remaining renderer-local codes.

`resolve(code)` maps a code — or a deprecated alias — to exactly one entry, and
returns nothing for an unknown code.

The finding and seam constructors are infallible because `ExposureClass` and
`SeamGripClass` are closed enums whose every label is a governed code. The gap
constructor takes an open `GapRecord.kind` string that may originate from an
external ledger, so it **fails closed**: it returns a code only when that code
is a governed entry, and the emission site skips a gap whose kind is not
registered rather than surfacing an unregistered code.

For every known kind the emitted diagnostic wire shape is unchanged: the
constructors produce the same code strings the previous inline `format!` calls
produced, so no golden output changes in this slice.

### No-evidence hover states

The hover on a position with no evidence (`hover_without_evidence`) states
the pending/clean condition the same way the pending marker does, and never
asks for an action that is already underway (#11253):

- A committed snapshot whose typed `analysis_outcome.kind` is
  `no_changed_lines` renders "found no changed lines against the base ref at its last analysis"
  (naming the snapshot's base when known) and says there is nothing to grade.
  Any other committed snapshot keeps the generic static-exposure text. A
  committed snapshot takes precedence over a queued or running attempt: the
  clean statement is scoped to "its last analysis", so it stays true (and
  honest about its age) while a refresh runs or after one failed.
- With no committed snapshot, a `queued` or `running` analysis attempt renders
  "analysis is in progress" and says the result will appear; it does not
  request `ripr.refresh`.
- With no committed snapshot and no queued or running attempt, the existing
  "has not analyzed this workspace yet" wording and `ripr.refresh` route stay.

The `ripr-diagnostic-analysis-pending` marker follows the same rule (#14447).
While no snapshot exists and an attempt is queued or running, the marker says
"ripr analysis is in progress" and that results replace it when the attempt
finishes, under recovery `analysis_running`, on push and on both pull paths.
A push client also gets that route when an unblocked refresh is about to
start an attempt; a pull client is asked to re-pull once the attempt is
queued. The marker does not request `ripr.refresh`. When the attempt ends
without a snapshot and no follow-up attempt starts, the marker returns to
recovery `save_or_refresh` and its "has not analyzed this workspace yet"
wording, unless the attempt failed with a recorded failure: then a bare retry
fails the same way (for example outside a Git work tree, or in a repository
with no commits), so the marker says "ripr could not analyze this workspace",
quotes the recorded failure (bounded and path-redacted, as the health status
carries it), and asks to fix that cause before saving or running
`ripr.refresh`, under recovery `fix_failure_then_refresh` with
`data.failure_kind` naming the failure kind. Its result id folds a digest of
the failure, so a different failure re-renders. Blocked states keep their own
recovery routes. A pull client is
asked to re-pull only when the served recovery route changes.

When `ripr.toml` cannot be loaded, the marker names the error: the parse
location, the source-free reason and a known "did you mean" hint, bounded and
without the path or any line of the file (#21100). `failure.message` in
`ripr/analysisStatus` carries the same text. Another load error is another
marker payload, so a client that holds the earlier one is sent the new one.

When a snapshot is committed and an attempt then fails because the requested
base does not resolve (`failure_kind` `base_unresolvable`), the retained
findings answer an earlier base, so they are withdrawn from service (#15312).
Push and both pull paths serve the same marker code with `data.state`
`withdrawn_analysis_failure`, recovery `fix_failure_then_refresh` and
`data.failure_kind`, saying "previously reported findings are withdrawn" and
quoting the recorded failure. The withdrawal holds while a retry is queued or
running and ends when an attempt publishes a snapshot or fails for another
reason; any other failure kind leaves the retained snapshot in service. A push
client receives the marker for its tracked documents, and a pull client is
asked to re-pull.

The marker's code, data kind and state are unchanged; #14447 adds only the
`analysis_running` recovery and its result id. These are advisory hover
words using static vocabulary; they make no runtime-outcome or
test-sufficiency claim.

## Required Evidence

- Every finding, seam, and gap code the emission path can produce resolves to
  exactly one catalog entry.
- An unknown or malformed code does not resolve.
- The gap constructor returns nothing for a kind that is not a governed entry,
  and the gap emission site does not emit a diagnostic in that case.
- No two entries share a code, and no alias collides with a code or alias.
- The emitted diagnostic code strings for known kinds are byte-identical to the
  previous inline construction, so existing LSP diagnostic fixtures are
  unchanged.
- Every catalog entry has closed actionability, recovery (or a typed
  unavailable reason), profile visibility, severity source, and non-claims.
- No catalog default is `stale`; stale is joined from instance witness state.
- An unknown code or a recovery kind that is not listed on the entry does not
  resolve to a guessed command.
- Client capability can hide optional presentation and cannot change catalog
  state.

## Non-Goals

- No per-code title, summary, or category metadata (#1662 PR B).
- No `codeDescription.href` projection or generated documentation pages (#1662
  PR B).
- No live attachment of catalog metadata onto LSP `data`, CLI, JSON, or SARIF
  wire fields; later #4675 slices project those fields.
- No complete producer migration or `check-diagnostic-catalog` conformance
  gate (#4676 / #1662 PR D).
- No analyzer classification, severity policy, support-tier, or gate policy
  change.

## Acceptance Examples

1. `resolve("exposed")` returns the exposure entry; `resolve("ripr-bogus")`
   returns nothing.
2. Building the seam code for every `SeamGripClass` variant yields a code that
   resolves, including the default-suppressed `strongly_gripped`,
   `intentional`, and `suppressed` classes.
3. Building the gap code for every known `GapRecord.kind`, including the
   externally-sourced `MissingArtifact`, yields a code that resolves.
4. Building the gap code for an unregistered kind returns nothing, and no
   `ripr-gap-*` diagnostic is emitted for it.
5. `metadata_for("weakly_exposed")` is `fix_site_ready` with `open_fix_site`;
   `metadata_for("ripr-gap-StaticLimitation")` is typed `no_bounded_action`.
6. `metadata_for_client("weakly_exposed", MINIMAL)` omits optional
   presentation and keeps the same actionability, recovery, and visibility.
7. `join_instruction_state(fix_site_ready, stale)` is `stale`; joining
   `static_limitation` with `fix_site_ready` stays `static_limitation`.

## Test Mapping

- `diagnostic_catalog.rs` unit tests cover non-empty codes, global code/alias
  uniqueness, single-entry resolution, every emitted finding/seam/gap code
  resolving, the gap constructor failing closed for an unknown kind, unknown
  codes not resolving, closed recovery/actionability invariants, the named
  fixture families, instance-only stale join, typed unavailable recovery, and
  capability-invariant catalog state.
- `crates/ripr/src/lsp/diagnostics/seam_diagnostic_tests.rs::gap_record_diagnostic_fails_closed_for_unregistered_kind`
  covers the emission site itself: a gap record whose kind is not a governed
  code produces no diagnostic, while a registered kind still emits one.
- `crates/ripr/src/lsp/diagnostics/seam_diagnostic_tests.rs::emitted_named_family_codes_keep_catalog_metadata`
  covers production constructors for pending, overflow, and unsupported
  markers: they keep their existing wire recovery ids and resolve to the
  catalog metadata for those families.
- `crates/ripr/src/lsp/backend/delivery_selection_parity_tests/analysis_pending_tests.rs::analysis_pending_marker_names_a_running_attempt_instead_of_asking_to_start_one`
  pins the pull marker's `analysis_running` route while an attempt is queued
  or running and the return to `save_or_refresh` after a failed state with no
  recorded failure;
  `analysis_pending_tests.rs::analysis_pending_marker_names_the_recorded_failure_after_a_failed_attempt`
  pins the `fix_failure_then_refresh` route, the quoted failure and the
  per-failure result id;
  `lsp/tests.rs::framed_push_client_pending_marker_names_the_running_first_analysis`
  pins the push marker on an unblocked didOpen and its retraction on commit;
  `lsp/tests.rs::framed_push_client_pending_marker_names_the_failure_after_a_failed_first_analysis`
  pins the push marker naming the failure after a failed first attempt;
  `analysis_pending_tests.rs::push_marker_recovery_shows_running_when_a_retry_starts_after_a_failure`
  pins `analysis_running` on a push save that retries a failed attempt; and
  `analysis_pending_tests.rs::analysis_pending_blocked_routes_win_over_a_running_attempt`
  pins blocked routes over a running attempt (#14447).
- `crates/ripr/src/lsp/tests.rs::hover_without_evidence_states_are_distinct_and_static` and
  the two `backend.rs::pull_disclosure_dedup_tests::no_evidence_hover_*` tests pin the in-progress
  and clean-workspace hover states against their discriminating negatives
  (idle session, snapshot without `no_changed_lines`).
- The existing LSP diagnostic unit tests continue to pass unchanged, pinning
  the byte-identical emitted code strings for known kinds.
- `crates/ripr/src/lsp/tests.rs::out_of_root_document_names_the_root_instead_of_save_then_refresh`
  pins the `outside_analyzed_root` pull marker, result id and workspace-status
  reason for a file outside the root, against an in-root never-saved file
  that keeps `save_then_refresh` (#15462).
- `crates/ripr/src/lsp/tests.rs::non_file_document_keeps_save_then_refresh_outside_a_root`
  pins that a buffer with no admitted file path (an `untitled:` document)
  keeps `no_analyzed_saved_content` while a root is set, and that no root
  keeps the stored reason (#15462).

## Implementation Mapping

| Surface | Responsibility |
| --- | --- |
| `crates/ripr/src/lsp/diagnostic_catalog.rs` | the governed registry, code constructors, resolution, recovery/actionability/profile metadata, and validation tests |
| `crates/ripr/src/lsp/diagnostics.rs` | finding, seam, and gap diagnostics build their `code` through the catalog constructors; gap emission fails closed on an unregistered kind |
| `crates/ripr/src/lsp.rs` | registers the `diagnostic_catalog` module |

## Metrics

- `lsp_diagnostic_catalog_entries`
- `lsp_diagnostic_catalog_unresolved_gap_kinds`

## Claim boundary

This contract establishes that every RIPR LSP diagnostic code is a governed
catalog entry, that unknown codes do not resolve, that an unregistered gap
kind is not emitted, and that registered codes carry producer-owned recovery,
actionability, and profile defaults. It does not improve analyzer evidence,
decide severity or gate policy, project documentation URIs, change rendered
wire fields, prove every emitted code has migrated, or claim that any
suggested recovery succeeds.
