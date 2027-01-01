# RIPR-SPEC-0214: MCP repair transaction projection — prepare, attempt reads, and receipt status

Status: proposed

Owner: mcp

Created: 2026-10-03

Linked issues:

- #7463 (bounded durable-attempt discovery without leaving MCP)
- #3090 (this slice: `ripr_prepare_repair`, `ripr_get_repair_attempt`,
  `ripr_get_receipt_status`, and the repair-attempt / receipt resources)
- #5268 (the discriminator gate names the unpopulated language-producer
  state instead of contradicting the same document's
  `discriminator_availability` block; populating canonical gaps for Rust
  findings stays the producer follow-up)
- #5199 (terminal receipt completeness and open-gap projection repair)
- #3087 (parent standard MCP server epic)
- #3088 (transport/discovery/read-only boundary slice; this slice keeps its
  SDK-owned dispatch and bounded framing)
- #3089 / RIPR-SPEC-0211 (sibling session-evidence slice; this slice
  supersedes its hard `repair_packet_ready: false` readiness pin with the
  committed producer repair-readiness evaluation and owns binding the
  repair boundary and repair-attempt link)
- #4668 (RepairCard MCP projection consumer; the seam list this slice
  exposes lets that work proceed)
- #5399 (durable read-time HEAD applicability and continuation parity;
  producer completeness remains separately owned by #5199)
- #5608 / #5744 (selected restart root and producer manifest root preserve
  literal Unix filename characters; canonical root admission stays intact)
- ADR 0022 (bounded read-only MCP adapter; this slice adds no execution
  authority)

Support-tier impact:

- None. The slice projects producer facts the CLI and LSP already compute;
  it adds no language support claim and runs no new analysis.
  [docs/status/SUPPORT_TIERS.md](../status/SUPPORT_TIERS.md)

Policy impact:

- None. No new output format, gate, badge, or report file is added; the
  repair documents are wire payloads bounded by the existing MCP byte caps.
  The wire failure vocabulary gains two typed codes (`attempt_not_found`,
  `attempt_invalid`); the reserved `superseded` code becomes reachable for
  session transactions bound to a non-current snapshot.

## Problem

An agent that found one actionable gap through the session-evidence slice
(RIPR-SPEC-0211) still had to leave the protocol to assemble a bounded
repair packet: no route named the committed readiness facts, no transaction
identity bound the evidence to one snapshot and item, and the durable
CLI-owned repair attempts and receipts were invisible to the adapter. Slice
B deliberately pinned readiness as a hard negative and left the
repair-attempt link an explicit null so this slice could extend the
documents without a breaking change.

## Durable inventory extension (#7463)

`ripr_list_repair_attempts` discovers the default durable CLI store before or
after refresh through the shared canonical inventory authority. A missing store
is empty and remains absent. A workspace root that no longer exists (deleted
after the server started) refuses with `workspace_unavailable` and restart
recovery, not `attempt_invalid` (#15321). Session transactions are explicitly
excluded.
Only manifest-bearing directories are inventoried; unpublished reservations are
excluded. Unrepresentable UTF-8 directory identity refuses the canonical store
inventory and projects typed `attempt_invalid`, without lossy or partial rows.
Valid summaries retain ID, state, seam, repository head and the existing shared
receipt/currentness projection. Invalid rows retain directory identity and a
bounded `attempt_invalid` refusal without unvalidated fields or local-root paths.

Optional `offset >= 0`, `limit >= 1`, and `inventory_id` are strictly validated;
null and unknown arguments are Invalid Params. Identity/directory order includes
invalid rows. Pages fit at most 256 rows and the full structured MCP envelope
budget, with honest totals, outside-page omitted count, returned count and
progressing continuation. The root/observed-HEAD/all-summary digest is independent
of page parameters; a changed observation refuses a named continuation with
`stale_inventory` and its current identity. Missing roots and store read failures
remain typed failures. No single row or disclosure is silently truncated.

The inventory is a live observation, not an atomic filesystem capture; output
bounds do not imply bounded whole-store validation work. Work runs on the
existing blocking read worker without holding the session lock. Transport and
cancellation ownership remain unchanged. Reads create no store, source edit,
verification command or durable attempt. Unknown-ID recovery names the discovered
MCP route; CLI diagnostics remain available for canonical store refusal detail.

## Behavior

`ripr mcp --stdio` gains three tools and two resource templates, all
read-only and without execution authority (ADR 0022):

- Tools `ripr_prepare_repair` (inputs `gap_id`, optional `snapshot_id`),
  `ripr_get_repair_attempt` (input `attempt_id`), and
  `ripr_get_receipt_status` (input `receipt_id`); resource templates
  `ripr://repair-attempt/{attempt_id}` and `ripr://receipt/{receipt_id}`.
  Tool and template names follow the registry established in #3088.
- `ripr_prepare_repair` evaluates the committed producer repair-readiness
  facts on one canonical item of the current completed snapshot. The
  evaluation is a fail-closed conjunction computed at snapshot commit time:
  candidate actionability (`#3281` predicate), an established discriminator
  (non-empty normalized discriminator; a producer-named missing
  discriminator is accepted only on a `weakly_exposed` finding, where the
  named value is the repair target), and an established fix site (a strong-oracle,
  high-confidence directly-related test on a shared edit-cage test-surface
  path; for a `weakly_exposed` finding that names its missing discriminator the
  fix site is instead the high-confidence directly-related test of graded
  non-strong oracle strength that the repair targets, exactly the "test to
  extend" `ripr repair` names, because a strong direct test would make the item
  exposed; the edit cage keeps that test byte-identical and admits only a new
  test function beside it, so `established_by` never tells the agent to extend
  it; an ungraded oracle, a lower-confidence relation or an off-surface
  path stays refused, and the packet's `fix_site.oracle_strength` and
  `established_by` say so). The first failing gate is the typed reason (`not_candidate_actionable`,
  `missing_discriminator`,
  `discriminator_not_populated_for_language`, `static_limitation`,
  `fix_site_not_established`,
  `fix_site_not_test_surface`). A fix site on the seam's own production file
  is not a test surface; it lifts `fix_site_not_test_surface` only when the
  shared seam validator admitted that seam with exactly that file's one
  governed inline `#[cfg(test)]` module as the edit target (#5516). The
  packet then states the module confinement (`inline_test_module`,
  `must_not_change`) using the same wording as the CLI before phase, and
  MCP-ready never exceeds `ripr repair`. A producer that names its missing
  discriminators (activation `missing_discriminators`, or a
  `Missing check value:` entry in `missing`) on any class other
  than `weakly_exposed` refuses as `missing_discriminator`; on a
  `weakly_exposed` finding with a populated canonical gap the named value
  is the discriminator the repair adds to the existing weak test, so the
  discriminator gate passes (#8717) and the fix-site gate and the shared
  seam validator below still decide, never the missing value alone. A finding whose canonical gap the producer
  withheld behind the finding's own typed static limitation refuses as
  `static_limitation` — the per-finding limitation, not the language,
  explains the missing fact (Python omits the canonical gap exactly when a
  static limit is present). A producer that names no missing discriminator
  and populates no canonical gap at all — a language producer that does not
  populate canonical gaps yet, today every Rust finding — refuses as
  `discriminator_not_populated_for_language`, naming the unpopulated
  producer condition so one document cannot contradict its own
  `discriminator_availability` block (#5268); the readiness reason and the
  `ripr_prepare_repair` ineligibility are the same evaluation.
- The conjunction ends with the shared seam-level repair validator (#8717).
  During `ripr_refresh` the adapter resolves every committed finding id
  through the same resolver `ripr repair <finding-id>` uses
  (`app::task_first::resolve_repair_subject_in`) over the refresh's
  diff-scoped classified seam inventory, and the item is repair-ready only
  when exactly one seam is named and the shared repair-admission gate admits
  it. A finding-ready item the validator refuses is not ready and keeps the
  validator's own explanation: `seam_already_gripped` (the seam's existing
  tests already check it), `seam_gate_refused` (route not ready, unresolved
  cross-language visibility or target, policy omission, uncommitted inline
  test target), `seam_ambiguous`
  (several seams name the finding; the resolver never picks) or
  `seam_not_found` (no classified seam names it). Before any item is
  resolved, the refresh also reads the truncation fact
  (`limit_info.analyzed < total`): when the seams the change can bind are
  truncated by the seam limit, or the limit is invalid, the adapter refuses
  every item
  with `seam_inventory_truncated` (#9108), ahead of every finding-level gate,
  and the validator's per-seam verdicts are not consulted. The limit is
  judged on those seams alone (#23758): the diff-scoped inventory counts the
  seams it would give evidence to, with the built-in default widened to the
  repair ceiling when every Rust file was admitted, and the repository's
  other seams do not count. The no-impact fast path builds no index and binds
  no seam, so only an invalid limit leaves it unestablished. The verdict is projected
  before the snapshot identity is computed, so the list summary, the
  `ripr_get_gap` readiness block, `ripr_prepare_repair` and the snapshot
  identity carry one decision, and a finding-level refusal remains the first
  failing gate except that `seam_inventory_truncated` outranks it. MCP never reads readiness from finding facts alone and keeps
  no parallel validator: `ripr_prepare_repair` cannot return a ready packet
  or an `awaiting_edit` attempt for an item `ripr repair` refuses.
- When the resolved seam and its bound candidate-current finding both
  report no static test path, preparation also requires the producer to
  establish that its owner is unreferenced in the workspace (#4668).
  The refusal remains `seam_gate_refused` through list, detail, and
  prepare. The RepairCard can still show the proposed target for inspection.
- When every gate is established, the tool creates one session repair
  transaction with a deterministic, root-bound `repair-attempt-` identity
  (the first 24 hex digits of a SHA-256 over schema version, snapshot id,
  canonical id, and root identity), an `awaiting_edit` state, the fix-site
  bounded packet (allowed edit surface limited to the test file,
  `must_not_change` edit-cage statements, stop conditions, before-evidence
  identity, an empty `command_routes` list with
  `command_route_limitation`), the shared non-claims, and resource links.
  Repeating the call for the same current snapshot, item, and root returns
  the same transaction and never creates a second one. Two fields are live
  and read again on each call, so they can differ between replays:
  `next.cli_repair_route` and `command_route_limitation` (below). They are
  not part of the stored transaction, whose `packet` on
  `ripr_get_repair_attempt` carries no route. The response byte bound applies
  to the served document. A live durable attempt that appeared since (below)
  turns the replay into the durable-attempt refusal, and a replay re-runs the
  consumed-source custody check, so an edit to a checked file made since the snapshot and before
  that check turns it into `stale_snapshot`. The check is point-in-time:
  the server does not lock workspace files, so an edit landing after the
  check is caught only by a later call. The transaction is
  in-memory like the snapshot: a restart drops it.
- Durable start on the ready packet (#20435): the session transaction gets no
  receipt, so a ready packet's `next.cli_repair_route` carries the complete
  before-phase `command` (`ripr agent repair --gap-id <canonical_id> --base
  <base> --root . --phase before`), spelled by the shared gap-bound start
  owner, with `run_from`, `gap_id`, `base`, `phase` and an ordering `note`.
  `base` is the refresh's explicit base, or else the default base the analysis
  resolved. The route is projected on a call only when the gap id resolves,
  over the snapshot's seam inventory, to the seam the packet is bound to
  (eligibility is as of the snapshot: a file added since is seen only after
  the next refresh, and the CLI start can refuse over it),
  `HEAD` and the base still name the analyzed commits, and none of the shared
  before-phase preconditions holds the start: the root is the Git top-level;
  check does not read the changed seam as having no test path; the seam's
  packet names a test file the edit can be confined to; no uncommitted tracked
  file, including a staged change to the inline target, refuses it;
  Cargo's build directory exists and is Git-ignored; and, when a seam limit
  applies, the uncapped seam locator finds the seam in a repository that holds
  no more seams than the limit (#23777: the CLI attempt still reads the
  whole-repository inventory capped at the limit, so it could not start or
  verify there, and `ripr repair` refuses that start itself). Otherwise the route is
  omitted and `command_route_limitation` names why and the next step (a long
  list of held files is named by its first five and a count). The
  projection cannot answer for the CLI's workflow locks, writability and
  containment of `target/ripr`, edit-cage baseline capture, or changes made
  after the call; the start rechecks the live workspace and can still refuse.
  MCP runs nothing.
- Single attempt per seam (#15244): when the shared CLI rule
  (`reusable_awaiting_attempt`: an ordinary durable attempt for the item's
  seam, awaiting its edit at the current HEAD) finds a live durable attempt,
  the tool refuses to create a rival session transaction. It returns the
  refusal shape with `ineligibility.reason` `durable_attempt_awaiting`,
  `attempt: null`, an additive `existing_attempt` (`attempt_id`, state,
  `origin: durable_cli`) with `links.repair_attempt`/`links.receipt`, and
  `next` routing to `ripr_get_repair_attempt`. Without a live durable attempt
  the session route above is unchanged. MCP has no attempt authority of its
  own, so it fails closed: a ready item with no seam binding, or an
  unreadable HEAD or attempt store, returns a typed failure
  (`no_snapshot`, `seam_not_found`, `analysis_failed`) and creates no session
  transaction. A store holding a manifest the inventory cannot read refuses
  the same way (`analysis_failed`, naming the unreadable manifests), since its
  seam cannot be told. The store is read without holding the session lock,
  and a snapshot replaced meanwhile refuses with `stale_snapshot` (carrying
  `current_snapshot_id`) before anything is created. MCP still creates and
  edits nothing durable.
- When a gate is not established, the tool returns an
  `isError: true` document with `repair_packet_ready: false`, the typed
  `ineligibility.reason`, and `attempt: null` (#11571, #11620). It is still
  the retained packet document, not a typed operational-failure document:
  it carries no nested `failure` member, and neither kind creates an
  attempt or guesses a field. The outer `isError` flag is the opposite of
  `repair_packet_ready`.
- When the seam lookup returns `seam_not_found` for a committed
  TypeScript-family preview finding or Python gap, prepare can still name the
  separate gap-bound CLI start in `next.cli_repair_route`
  (`next.kind: "run_cli_repair"`). This route is advisory and uses the shared
  gap-packet admission; the CLI rechecks the live workspace. Its `gap_id` is
  the canonical id the CLI accepts: for a TypeScript-family item that is the
  projected `gap:typescript:...` id, not the item's probe-shaped MCP canonical
  id. The nested `mcp` follow-up keeps the item id MCP can resolve; it does not
  substitute the CLI-only projected id. The refusal,
  `repair_packet_ready: false`, and `attempt: null` still describe the MCP
  transaction. If no CLI gap route is available, the existing
  manual next step and any stub route remain.
- `ripr_get_repair_attempt` and the `ripr://repair-attempt/{attempt_id}`
  resource read one transaction by identity: session transactions answer
  first; otherwise the durable attempt store of this session's root is
  inventoried through the shared repair-attempt authority and a valid
  manifest projects its state, repository head, seam identity, artifact
  digest bindings, follow-up command display string, typed `CommandSpec`
  routes when the retained packet carries valid ones (each projected
  exactly, with the human display marked as never execution authority and
  `shell_required` / `manual` modes visibly non-direct), limitations,
  non-claims, and after-phase bindings. The host-local root path is
  intentionally not projected (ADR 0022 hashing posture).
- At a current HEAD, a durable attempt's `next_command` uses the shared
  application selected-attempt action behind `ripr agent status --attempt`.
  Current awaiting work retains its after continuation. A finished current
  result offers no command; failed, incomparable and open-gap work offers the
  same new before-attempt recovery as CLI. Retained packet `command_routes`
  are available only for the selected current after action, never as a
  restart authority. A restart display string is not parsed into typed
  command authority. Historical or unknown HEAD still offers no command or
  routes. Receipt classification, identity and retained bytes are unchanged.
  The decision is shared with the CLI, but the rendered root binding is not
  (#10009): the CLI display binds the selected repository path — a Unix
  backslash is a filename character, while Windows separators retain their
  existing normalization — so a pasted command runs from any working
  directory, while this bounded projection renders the same actions with the
  portable root `.`, exactly like the repair card's next-action display: the
  host-local root path stays unprojected and the display is never execution
  authority. Trust-bound or store-qualified continuations keep the persisted
  advanced spelling on both surfaces. Generic report/artifact display text
  must not define executable root identity. These advisory strings remain
  separate from typed `CommandSpec` execution authority.
- `ripr_get_receipt_status` and the `ripr://receipt/{receipt_id}` resource
  project the current receipt state for one attempt identity (receipt ids
  are attempt-bound). The status vocabulary is `awaiting_edit`,
  `after_pending`, `verification_pending`, `improved`, `closed`,
  `unchanged`, `regressed`, `limited`, `stale`, `invalid`; durable manifest
  states map onto it, and a finished attempt with a digest-bound terminal
  receipt projects the receipt document with its exact byte bindings. The
  terminal projection consumes the same `AgentReceiptReading` as CLI status:
  advisory plus improved static grip reports `improved`; complete unchanged
  and regressed receipts preserve their movements; complete `changed` stays
  open and reports `limited`. Producer-invalid status reports `invalid` first;
  recorded stale and gap-mismatch lifecycle states retain `stale` and `invalid`
  before other incomplete or unavailable producer completeness reports
  `limited`, even when static movement improved. Advisory regression retains
  the trimmed, case-insensitive legacy `static_movement.state` fallback after
  `provenance.movement` and before `seam.change`; it cannot bypass completeness.
  Receipt presence alone never reports `closed`;
  the declared vocabulary and schema stay unchanged. Producer completeness,
  static movement and runtime execution remain separate evidence axes. Session transactions
  report `awaiting_edit` with an explicit null receipt: RIPR performs no
  verification and issues no receipt, so the external client owns the edit,
  the verification execution, and the receipt under its own authority.
- Fail-closed states: before the first successful refresh,
  `ripr_prepare_repair` fails with `no_snapshot`; the two reads route
  through the durable store and fail with `attempt_not_found`. During an
  attempt the tools report `analysis_in_flight`. An unknown item fails with
  `item_not_found`. The supported stdio transport admits one request through
  its reply flush, so a refresh queued behind a durable read cannot begin
  during that read, and a read written during a refresh is held until the
  refresh reply is flushed, unless that refresh was cancelled, after which
  the read reports `analysis_in_flight` (#15983). The session guard is evaluated at read
  admission; this slice adds no concurrent public transport or response-time
  lease. An
  unknown attempt or receipt identity fails with
  `attempt_not_found`; a durable manifest that fails canonical validation
  fails with `attempt_invalid`; a session transaction bound to a snapshot
  that is no longer current fails with the reserved `superseded` state and
  the current snapshot identity. A document over the response bound fails
  with `result_too_large`. Unknown tool arguments are rejected at the
  dispatch edge with `INVALID_PARAMS`.
- `ripr_get_gap`'s readiness block now reports the committed producer
  repair-readiness facts, and a live session transaction binds the item's
  `repair_attempt` link (removing the reservation note); without a
  transaction the link stays an explicit null.

## Required Evidence

- Unit controls over session transactions: the complete ready route
  creates exactly one replay-resistant attempt; missing producer facts
  produce the honest negative document and no attempt; stale and unknown
  items fail closed; a checked source or test file (one with a captured digest
  among the bound seam's evidence files, or the item's own and fix-site files,
  compared in native spelling so a Unix backslash file name is its own file) edited or
  deleted after the snapshot refuses with `stale_snapshot` through the same
  consumed-source custody check the repair card uses, ahead of the ineligible
  documents, and never creates or replays a ready transaction over an edit
  the check observed (an edit after that point-in-time check is caught only by
  a later call, since files are not locked); a proposed new
  test file with no captured digest is not checked and is disclosed in the packet's `limitations`, as are non-Rust items; a ready Rust item whose own path, or an existing fix-site test, has no captured digest refuses with `data.custody: not_verifiable` and no refresh promise (#15240); attempt identity is root-bound; a refresh that changes
  the evidence supersedes the prior transaction; session receipt status
  stays `awaiting_edit`; unknown and canonically invalid durable attempts
  fail closed in a temporary store.
- #5268 honesty controls: a finding with no canonical gap and no
  producer-named missing discriminator refuses as
  `discriminator_not_populated_for_language` in both the gap document's
  readiness block (which agrees with its own `discriminator_availability`
  block) and the negative `ripr_prepare_repair` document, while a
  producer-named missing discriminator on a non-weak class keeps the
  `missing_discriminator` refusal and a finding whose gap the producer withheld behind its own
  typed static limitation refuses as `static_limitation`, never as a
  language-wide gap. Flipping a refusal back to a contradiction or a
  misattribution must fail these controls.
- #8717 weak-discriminator controls: a `weakly_exposed` finding that names
  its missing discriminator with a populated canonical gap and a directly
  related fix site is finding-level ready, while the same named value on
  every non-weak class, a weak finding without a canonical gap, and a weak
  finding without a fix site stay refused with their typed reasons. The
  real stdio control on the `is_adult` weak-boundary fixture asserts the
  boundary item is repair-ready only when `ripr repair` admits its seam,
  never an item the CLI refuses. Restoring the blanket
  `missing_discriminator` refusal or dropping the class condition must fail
  these controls.
- Vocabulary and projection controls: the receipt-status mapping over the
  shared receipt reading and subordinate presence lifecycle. Producer-backed
  controls cover complete improved, changed, regressed and unchanged, typed
  incomplete improved, missing outcome improved and invalid outcome improved
  (plus the `PartialWithLimitations` typed sibling). Each case uses a fresh
  real Git fixture, actual prepare/finish and receipt binding, real produced
  verify/receipt bytes and immutable terminal retention before comparing CLI
  status with the MCP document. Actual byte hashes/sizes, repeated reads and
  intentional digest tamper are checked. These source tests do not establish
  stock-process parity or installed CLI receipt issuance; #3091 retains that
  transport acceptance. Restoring presence-only closure or dropping producer
  completeness must fail the corresponding control.
- `CommandSpec` projection round-trips direct, shell-required, and manual
  modes without granting display authority, and a removal experiment shows a
  spaced display argument cannot be reconstructed from the display string.
- Wire controls: the SDK session (`crates/ripr/tests/mcp_sdk.rs`) checks
  that discovery contains named tools and resource templates, including this
  slice's three tools and two templates, and that the workspace-status
  inventory counts match the advertised tool bounds; it does not assert an
  exact discovery set. The stdio fail-closed control pins the typed
  pre-refresh failures for the new tools, and the inline-version recovery
  control checks the advertised tool count of the current catalog. When this
  slice landed, these controls pinned the then-complete seven-tool,
  four-template surface; that count is the slice's historical baseline (see
  Metrics), not a current inventory promise.

## Non-Goals

- No source edit, test authoring, process launch, or verification or
  mutation command execution; the external client's approval and sandbox
  policy remains authoritative for every command a returned route names.
- No durable attempt creation: `begin_repair_attempt_with_identity` stays
  CLI-owned (`ripr agent repair --phase before`); MCP reads the durable
  store read-only and never writes it.
- No command-route reconstruction from display prose; a route that does
  not validate as a typed `CommandSpec` stays unprojected with an honest
  limitation.
- No receipt issuance; receipt state binds producer-retained bytes and is
  re-validated on every read, never joined by mtime or latest-file
  convention.
- No seam-pipeline target-admission rerun; the fix site is the strongest
  producer test grip, not an admitted seam target.
- No custom LSP request expansion; MCP and LSP remain peers over shared
  producers.
- No provider-specific configuration. The analysis configuration posture
  follows #6825 (the workspace's own `ripr.toml` is honored; provider
  configuration stays unloaded); the repair-transaction tools read the
  committed snapshot and durable store and load no configuration of
  their own.
- No support-tier promotion.

## Acceptance Examples

1. A stock MCP client refreshes, lists gaps, and calls
   `ripr_prepare_repair` for one ready item twice: both calls return the
   identical bounded packet with one `repair-attempt-` identity, an
   `awaiting_edit` state, the test-file-only allowed edit surface, empty
   `command_routes` with the typed limitation, and the resource links; the
   item's `ripr_get_gap` document now binds the same repair-attempt link.
2. The same client prepares an ineligible item (missing discriminator) and
   receives `repair_packet_ready: false`, the typed ineligibility reason,
   and `attempt: null` — with no attempt discoverable afterwards.
3. `ripr_get_repair_attempt` for a durable CLI attempt of the same root
   projects the manifest state, artifact digest bindings, and typed
   `CommandSpec` routes with `display_is_execution_authority: false`; a
   garbage manifest fails closed with `attempt_invalid`.
4. `ripr_get_receipt_status` for a finished durable attempt with a retained
   terminal receipt projects a status no stronger than the shared producer
   reading, with the receipt's exact byte bindings: complete improved stays
   `improved`, complete changed stays open as `limited`, and incomplete or
   invalid completeness cannot claim improvement. Static movement stays in
   the original producer document. A session transaction reports
   `awaiting_edit` with an explicit null receipt.
5. Before any refresh, `ripr_prepare_repair` fails closed with
   `no_snapshot` and the two reads fail closed with `attempt_not_found`; a
   refresh that changes the evidence fails an old transaction with the
   reserved `superseded` state and the current snapshot identity.
6. Durable reads share CLI's read-time HEAD applicability, independently of
   retained byte authentication and recorded after admission. An ordinary
   awaiting attempt remains current on a descendant; a diverged or unreadable
   HEAD suppresses stored continuation and typed routes. A finished attempt
   uses its exact after HEAD, so a later descendant is historical. Both
   documents expose `currentness.state`, `head_current` and `evidence_head`;
   recorded `after_current` remains separate. Historical/unknown applicability
   weakens otherwise actionable receipt status to `stale`/`limited` while
   retaining its document; invalid/limited producer results stay non-success.
   This checks HEAD applicability, not dirty-byte identity. Reads never alter
   the manifest or reconstruct evidence from a compatibility receipt.
   Session transactions and tombstones resolve immediately under the lock;
   only independent durable fallback runs on a blocking worker outside it.
   Timers/teardown must not run synchronous Git on the async executor. This
   adds no new stdio concurrency or early Git cancellation guarantee.

## Test Mapping

- `crates/ripr/src/mcp/repair/tests.rs` — session transaction route,
  ineligibility, fail-closed states, root-bound identity, supersession,
  receipt status, durable-store negatives, vocabulary mapping, and
  `CommandSpec` projection experiments. #5199 gives every semantic fixture
  one independently selectable owner over the same actual producer/retention
  route: `complete_improved_receipt_preserves_improvement`,
  `complete_changed_receipt_never_closes_the_gap`,
  `typed_incomplete_receipt_never_claims_improvement`,
  `partial_incomplete_receipt_never_claims_improvement`,
  `missing_outcome_receipt_never_claims_improvement`,
  `invalid_outcome_receipt_preserves_invalid_status`,
  `complete_unchanged_receipt_preserves_unchanged_status` and the existing
  `regressed_movement_survives_the_presence_lifecycle`. A failing case cannot
  prevent another case's exact test selector from running.
  Literal adapter controls
  `terminal_receipts_preserve_stale_and_mismatch_before_completeness` and
  `terminal_legacy_regression_preserves_completeness_and_field_precedence`
  separately pin lifecycle specificity, producer-invalid precedence,
  legacy normalization and field priority, incomplete/missing-status guards,
  and near-token refusal. They do not establish producer or retention
  authenticity for those compatibility inputs.
- `crates/ripr/tests/mcp_cli_repair_parity.rs::ready_prepare_packet_command_reaches_a_durable_receipt`
  `::replayed_prepare_reads_the_durable_command_again`,
  `::prepare_withholds_the_command_until_the_build_directory_is_ignored`,
  `::prepare_withholds_the_command_over_a_staged_inline_target` and
  `::prepare_below_the_git_top_level_names_the_server_restart` (#20435).
- `crates/ripr/src/mcp/gaps/tests.rs` — the committed producer
  repair-readiness evaluation and its fail-closed gates.
- `crates/ripr/tests/mcp_stdio.rs`
  `mcp_readiness_never_exceeds_the_cli_repair_gate` and
  `mcp_ready_item_is_the_item_the_cli_repair_gate_admits` — real-stdio
  parity of list, get_gap and prepare readiness against `ripr repair`
  (#8717).
- `crates/ripr/tests/mcp_stdio.rs`
  `mcp_prepare_repair_agrees_with_the_cli_on_inline_test_seams` and
  `crates/ripr/src/mcp/gaps/tests.rs::inline_admission_lifts_only_the_matching_non_surface_fix_site`
  — one governed inline module is repair-ready with the module confinement
  stated, two candidate modules stay refused, and the lift needs the exact
  admitted file (#5516).
- `crates/ripr/src/mcp/protocol/tests.rs` +
  `crates/ripr/src/mcp/server_tests.rs` —
  descriptors, vocabulary, instructions, dispatch-edge rejections, and
  pre-refresh typed failures.
- `crates/ripr/tests/mcp_sdk.rs`, `crates/ripr/tests/mcp_stdio.rs` —
  hosted wire interop controls.
  `resource_reads_match_tools_after_refresh` pins repair-attempt and
  receipt tool/resource parsed-document equality on a prepared B4
  session transaction (#7145).

## Implementation Mapping

| Surface | Responsibility |
| --- | --- |
| `crates/ripr/src/mcp/repair.rs` | readiness-gated session transactions, deterministic root-bound attempt identity, durable attempt/receipt projection, `CommandSpec` document projection, receipt-status vocabulary mapping |
| `crates/ripr/src/mcp/repair_admission.rs` | per-finding verdicts from the shared seam-level repair validator over the refresh's seam inventory, with typed seam refusal codes (#8717) |
| `crates/ripr/src/mcp/gaps.rs` | producer repair-readiness evaluation at snapshot commit time; readiness block and live repair-attempt link in the evidence document |
| `crates/ripr/src/mcp/workspace.rs` | session repairs map (in-memory, restart-drops), shared `AttemptFailure::with_data`, link injection in `get_gap` |
| `crates/ripr/src/mcp/protocol.rs` | tool/resource-template descriptors, output schemas, instructions, status surface lists, failure vocabulary |
| `crates/ripr/src/mcp/server.rs` | dispatch arms and resource reads for the three tools and two templates |
| `docs/interop/mcp.md`, `docs/adr/0022` (Slice C note) | operator-facing surface and authority boundary record |
| `docs/specs/README.md` + `.ripr/traceability.toml` | spec registration and test traceability |

## Metrics

- `mcp_tools` (7) and `mcp_resource_templates` (4) on the slice surface:
  the historical baseline when this slice landed (it contributed three tools
  and two templates). Later slices grew the catalog; the current inventory
  is whatever `ripr_workspace_status` reports, not this count.
- typed pre-refresh failure controls on the wire for the three new tools
  (target: prepare → `no_snapshot`; attempt/receipt reads →
  `attempt_not_found`)
- zero created attempts for ineligible items (negative invariant)
