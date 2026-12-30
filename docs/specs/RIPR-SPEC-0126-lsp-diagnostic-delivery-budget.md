# RIPR-SPEC-0126: LSP diagnostic delivery budget

Status: accepted

This specification defines the pure, deterministic delivery-budget projection
for passive LSP diagnostics. It is the PR-A contract for issue #1582.

## Problem

The budget runs after producer-owned canonical identity, profile eligibility,
actionability, causal attribution, and evidence readiness have been established.
It does not create, merge, split, strengthen, weaken, renumber, or delete
canonical evidence. It does not change gate authority.

The diagnostic producer must make profile admission explicit. An ordinary
finding emitted after `finding_is_visible_in_profile` passes carries
`data.delivery_eligible: true`. The delivery bridge reads that signal only
after the existing gap-ledger and classified-seam authorities; those more
specific producer decisions retain precedence. The preview packet verdict
(`preview_actionability.repair_packet_ready`) gates the repair-packet surface
(code actions), not diagnostic delivery (#6847): a profile-admitted preview
finding delivers through its producer stamp like every other ordinary
finding, at advisory severity. Missing or false signals remain fail-closed.

The limited-run scope-guard disclosure (#4325) carries the same producer-owned
signal: the `ripr-scope-diff-oversized` workspace warning is delivered because
its producer stamps `data.delivery_eligible: true`, not because of its code.
The governed code is an identity, not an eligibility authority, so the same
warning without the stamp — and any lookalike code — stays fail-closed and is
recorded as `profile_filtered`.

The selector receives:

- a stable canonical identity;
- a stable document identity;
- the UTF-8 byte size of the normalized passive payload. The normalized
  payload leaves out the `data.evidence_identity` member stamped into seam
  diagnostics: it names the refresh attempt (`snapshot:<generation>`), not
  evidence, and its width grows with the age of the session;
- optional inline-detail byte size;
- producer-owned eligibility;
- producer-owned repair-route, causal, and evidence-order ranks.

The selector never infers product or business severity from names, paths,
visibility, crate names, prose, line numbers, traversal order, wall-clock
time, or hash-map order.

## Behavior

The schema version is 'lsp-diagnostic-budget-v1'. The selection-order version is
'evidence-order-v1'. A budget contains positive finite limits for:

- items per document;
- items per workspace response;
- serialized passive-payload bytes;
- inline detail bytes.

Contradictory or zero limits are rejected. A caller must choose an explicit
safe fallback; this pure evaluator never silently disables bounding.

The result contains:

- snapshot/profile/budget identity;
- complete-evidence identity;
- continuation or inspect route;
- total canonical and profile-eligible counts;
- selected canonical items and exact serialized bytes;
- every omitted canonical identity and omission reason;
- complete eligible bytes where measured;
- overflow state and the set of active overflow reasons.

Profile-filtered items are recorded as 'profile_filtered' but do not consume the
passive delivery budget. Eligible items omitted by a finite limit are recorded
as 'document_item_limit', 'workspace_item_limit', or 'serialized_byte_limit'.

## Selection

Eligible items are traversed exactly once in this producer-owned order:

1. repair-route rank;
2. causal rank;
3. evidence rank;
4. canonical identity;
5. document identity.

Lower rank values are selected first. The final identities make ties stable.
Per-document and workspace item limits are applied before serialized-byte
limits. If the first eligible item alone exceeds the byte budget, it remains
selected so the canonical item is never silently hidden; the result remains
explicitly overflowed. The exception permits only that lone first item: later
items, including zero-byte items, are omitted while the selected total exceeds
the limit. A sum that exceeds `usize::MAX` is above every admitted byte limit,
including a limit of `usize::MAX`; saturating accounting must not admit it.
Exactly fitting totals remain selectable when count limits permit.

Inline detail that exceeds its limit does not remove its canonical item. The
item remains selected with 'inline_detail_omitted', and a later typed retrieval
surface can provide the complete detail.

The selected set is a bounded working view. It is not a product-risk ranking
and does not imply that omitted items are less important.

## Workspace-status projection

The workspace-status producer may expose the evaluator result under
`diagnostic_budget`. The projection preserves the evaluator's schema and
includes selected and omitted canonical identities, omission reasons, byte
totals, overflow reasons, budget/evidence identities, and the continuation
route. It also reports `diagnostic_budget_state` separately:

- `available` means the budget was evaluated for the current snapshot;
- `unavailable` includes a machine-readable reason: `no_snapshot`,
  `serialization_failure`, or `evaluation_failure`. Failure states may also
  carry producer error detail for diagnostics; the reason code is the stable
  client contract.

When inline detail bytes are not produced by the diagnostic producer, the
projection must say `inline_detail_measurement: "not_available"`; it must not
present a fabricated zero as measured detail evidence.

The delivery bridge populates the causal rank from producer-stamped identity:
a diff finding (a `finding_id`, no `seam_id`, not a gap-ledger row) is
change-caused and ranks ahead of repository seam inventory rows and ledger
rows. The evidence rank of a finding is its position in the order `ripr check`
renders (`output/json/findings_priority.rs`); a row that groups several findings
takes the best position among them. So a list cut by a limit keeps the findings
`ripr check` puts first. The repair-route rank remains unset; that is an explicit
limitation until real diagnostic producers populate it.

The byte limit of a snapshot is 64 KiB plus the size of its change-caused
findings, at most 448 KiB more. Repository inventory rows therefore never get
more than the 64 KiB, and a change across several packages is not cut to its
first 25 findings. The budget identity names the highest possible
limit (512 KiB), not the bytes of the snapshot: a changed message must not give
every other document a new result id.

## Required invariants

- Equal inputs in any discovery order produce equal results and bytes.
- Equal evidence produces an equal selection and equal measured bytes at
  every refresh generation of a session: a long-lived server and a server
  started on the same workspace serve the same diagnostics.
- A finding on a changed line is selected before any repository seam
  inventory row, so a full refresh never omits it for inventory rows.
- Adding a lower-ranked item does not reshuffle existing selected identities.
- Every canonical input is present in exactly one selected or omitted result.
- Profile-filtered items never consume an item or byte budget.
- A profile-admitted ordinary finding is eligible only through the explicit
  producer-owned `delivery_eligible` signal.
- The scope-guard disclosure warning (RIPR-SPEC-0141) is eligible only through
  the same explicit producer-owned `delivery_eligible` signal; its catalog code
  alone admits nothing.
- Existing gap-ledger and classified-seam eligibility signals take precedence
  over the ordinary-finding signal; the preview packet verdict gates the
  repair-packet surface, not diagnostic delivery (#6847).
- The preview-withheld marker (`ripr-diagnostic-preview-withheld`, #11296) is
  budget-exempt: it is not a budget item, takes no document, workspace or
  byte slot, and is always served after the budgeted diagnostics of its
  document, so it can neither crowd out an eligible diagnostic nor be dropped
  by a cap. The exemption requires the governed code and source `ripr`; a
  lookalike code or a foreign source is budgeted like any unstamped
  diagnostic. Because it is exempt, the producer bounds it instead: at most
  one marker per file and at most 50 markers per analysis snapshot (files in
  path order); since #13442 per-line preview rows share that same 50 cap, with
  markers reserved first, and rows beyond the remaining cap are silent apart
  from the marker count; the status `withheld_findings` counts still disclose every
  withheld finding beyond the cap. The same code, exemption and cap cover the
  static-gap marker for non-preview files (#11798); the two share the 50-marker
  budget and differ only in `data.kind` and message.
- Overflow is machine-readable and cannot be presented as a complete inventory.
- Complete evidence identity is independent of the passive budget.
- Transport, pull/push, status, client, and gate policy are out of scope for PR A.

## Follow-up contracts

PR B applies this evaluator to LSP status and push projection. PR C provides
pull parity and result identity. PR D provides stateless complete-evidence
continuation and stale-continuation errors. Those layers must consume this
result without deriving a second ordering or canonicalization rule.

The delivered omission projection (#2596, #7770) appends the same typed
`ripr-diagnostic-budget-omitted` limitation to push, document pull, and workspace
pull payloads from the committed selection's document omission record. It does
not consume another canonical evidence slot or become a source finding. Profile
exclusions alone do not create this delivery limitation. The document result ID
hashes the delivered payload including the marker, so changed omission counts,
scope, budgets, identities, or recovery route cannot remain `unchanged` merely
because the selected findings are identical. Equivalent payloads remain
`unchanged`; under-budget snapshots retract the marker, and quarantine withdraws
it with the saved-state diagnostics. Request URI aliases use the stored document
key for both selection and omission lookup. Packaged editor acceptance remains
separate from these server transport and identity contracts.

## Required Evidence

The PR-A proof must show that the evaluator accounts for every canonical input,
records exact omission reasons, keeps profile-filtered items outside the budget,
and produces the same result for equivalent input orderings.

## Non-Goals

- Applying the selector to live LSP push or pull transport.
- Implementing continuation storage or client UI.
- Re-ranking canonical evidence by inferred product or business severity.
- Changing gate, actionability, causal-attribution, or canonicalization authority.

## Acceptance Examples

- A document cap omits later eligible identities with `document_item_limit`.
- A workspace cap omits later eligible identities with `workspace_item_limit`.
- A byte cap omits later eligible identities with `serialized_byte_limit`.
- Oversized inline detail keeps its canonical item and reports
  `inline_detail_omitted`.
- Profile-filtered items are recorded but never consume a delivery slot.
- Equivalent input order produces byte-equivalent selected and omitted identity
  order.

## Test Mapping

The pure fixtures live in
`crates/ripr/src/lsp/diagnostic_budget/tests.rs` and cover deterministic
ordering, document/workspace/byte limits, oversized detail, profile filtering,
the scope-guard producer-signal boundary, and invalid budgets. The delivered
push and pull surfaces for the scope-guard warning are covered by
`crates/ripr/src/lsp/tests.rs::oversized_diff_warning_snapshot_prepares_commits_and_publishes`.
The preview packet-verdict/delivery-stamp boundary is covered by
`crates/ripr/src/lsp/diagnostic_budget/tests.rs::producer_stamp_delivers_packet_not_ready_preview_finding`
(#6847, #6848); both-profile publication of a packet-not-ready preview finding
and cross-surface listed-id resolution are covered by
`crates/ripr/src/lsp/tests.rs::typescript_preview_finding_publishes_in_both_profiles_despite_incomplete_packet`
and
`crates/ripr/src/lsp/tests.rs::list_actionable_item_ids_resolve_through_collect_context_for_all_language_classes`.
The marker exemption and its negative controls are covered by
`crates/ripr/src/lsp/diagnostic_budget/tests.rs::preview_withheld_marker_is_budget_exempt`,
and the producer cap by
`crates/ripr/src/lsp/diagnostics/diagnostic_policy_tests.rs::withheld_preview_markers_are_capped_per_snapshot`.
Session-independent byte measurement is covered by
`crates/ripr/src/lsp/diagnostic_budget/tests.rs::byte_budget_measures_a_seam_diagnostic_without_its_session_identity`
and
`crates/ripr/src/lsp/diagnostic_budget/tests.rs::byte_budget_selection_does_not_depend_on_session_age`,
the evidence rank and the byte limit by
`crates/ripr/src/lsp/diagnostic_budget/tests.rs::a_cut_list_keeps_the_findings_check_puts_first`
and
`crates/ripr/src/lsp/diagnostic_budget/tests.rs::findings_of_the_change_enlarge_the_byte_limit`,
and the causal rank by
`crates/ripr/src/lsp/diagnostic_budget/tests.rs::change_caused_finding_is_selected_before_seam_inventory_rows`
and
`crates/ripr/src/lsp/diagnostic_budget/tests.rs::only_a_diff_finding_gets_the_change_caused_rank`.
Over the real wire,
`crates/ripr/tests/lsp_lifecycle/incremental_differential.rs::long_lived_session_serves_what_a_fresh_session_serves`
compares the pull report of a session past its tenth refresh with a fresh
session's after each external edit, under an overflowing seam inventory.
The focused omission payload, identity, alias, retraction, quarantine and
previous-result controls live in
`crates/ripr/src/lsp/backend/delivery_selection_parity_tests/omission_tests.rs`.
Its parity test reads a framed push publication from the real committed-snapshot
restoration path and compares the complete payload with both pull handlers for
document, workspace and byte overflow. It does not qualify the editor package.

### Bounded scalar assurance (#12109)

`diagnostic_budget/kani_proofs.rs::budget_item_limits_hold_over_walk` specifies
one combined four-item walk across two documents, with document/workspace
limits in `1..=3`, positive byte/detail limits and arbitrary `usize` payloads
and details. The walk commits actual selected payloads. Independent `u128`
arithmetic checks exact selection, omission-reason priority, counts, bytes,
and detail flags, including the maximum admitted byte limit. Reachability
covers require document-plus-byte pressure and workspace-plus-byte pressure,
as well as a maximum-limit byte refusal. The byte-only harness retains its
separate claim without excluding `usize::MAX`.

`diagnostic_budget/budget_composition_tests.rs` supplies ordinary parity:
73,728 finite four-step scalar walks, plus actual evaluator controls for
combined document/byte omissions, exact fit at `usize::MAX`, arithmetic
overflow refusal, and the lone oversized first-item exception. These tests
use declared sizes; they do not allocate payload buffers of those sizes.

The scalar harnesses do not verify sorting, maps, canonical identity,
serialization, transport, allocator behavior or filesystem/process behavior.
Ordinary tests are not native Kani results; native assurance requires exact
source/configuration execution and complete required covers under SPEC-0371.

## Implementation Mapping

- `crates/ripr/src/lsp/diagnostic_budget.rs` — versioned budget types and pure
  selector.
- `crates/ripr/src/lsp.rs` — internal module registration.

## Metrics

PR B owns runtime emission of these reserved metrics when the evaluator is
connected to LSP delivery:

- `lsp_diagnostic_budget_selected_items`;
- `lsp_diagnostic_budget_omitted_items`;
- `lsp_diagnostic_budget_overflowed`.

PR A defines their names and does not emit them yet.

## Proof

The PR-A fixture suite covers deterministic ordering, per-document and
workspace limits, serialized-byte overflow, oversized inline detail,
profile-filtered items, and invalid budgets.
