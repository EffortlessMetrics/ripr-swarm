# RIPR-SPEC-0215: MCP repair card projection

Status: proposed

Owner: mcp

Created: 2026-10-05

Linked issues:

- #4668 (this slice: `ripr_get_repair_card` and the
  `ripr://repair-card/{canonical_id}` resource; closes the MCP half of
  the RepairCard transport parity issue)
- #3087 (parent standard MCP server epic)
- #3088 / RIPR-SPEC-0211 (transport/discovery/session-evidence slices; this
  slice keeps their SDK-owned dispatch, bounded framing, and snapshot
  freshness contract)
- #4667 / RIPR-SPEC-0194 (the `ripr agent card` CLI handoff; this slice
  projects the same `RepairCardV1` through the same
  `app::repair_card_handoff` assembly authority)
- RIPR-SPEC-0198 (the standard-LSP repair card projection; this slice is its
  MCP peer — same card, same producers, different transport binding)
- RIPR-SPEC-0214 (sibling repair-transaction slice; the card's attempt block
  reads the same durable store the attempt/receipt tools expose, and session
  transactions stay reachable only through those tools)
- ADR 0022 (bounded read-only MCP adapter; this slice adds no execution
  authority)

Support-tier impact:

- None. The slice projects producer facts the CLI and LSP already compute;
  it adds no language support claim and runs no new analysis.
  [docs/status/SUPPORT_TIERS.md](../status/SUPPORT_TIERS.md)

Policy impact:

- None. No new output format, gate, badge, or report file is added; the card
  document is a wire payload bounded by the existing MCP byte caps. The wire
  failure vocabulary gains the six `AgentCardRefusalKind` spellings
  (`seam_not_found`, `policy_omitted`, `witness_unavailable`,
  `identity_unnameable`, `budget_overflow`, `incomplete_inventory`); `policy_omitted` is
  reachable through the refresh-time configuration (#10718); `witness_unavailable`
  stays named for wire stability even though this slice cannot reach it.

## Problem

An agent that identified one actionable canonical item through the session
evidence and repair-transaction slices still had to leave the protocol to
assemble the bounded repair card `ripr agent card` and the standard language
server project: no MCP route named the seam-bound card facts (changed
behavior, exact blocker, fix instruction, edit cage, attempt state, typed
next action) for one item of the committed snapshot. Slice B deliberately
left card projection out of the gap evidence document so this slice could
bind the card's producer facts at snapshot commit time without a breaking
change.

## Behavior

`ripr mcp --stdio` gains one tool and one resource template, both read-only
and without execution authority (ADR 0022):

- Tool `ripr_get_repair_card` (inputs `canonical_id`, optional `snapshot_id`) and
  resource template `ripr://repair-card/{canonical_id}`, routing
  canonical item ids exactly like `ripr://gap/{canonical_id}`.
- The tool and the template project the same versioned `repair_card.v1`
  document the CLI `ripr agent card` handoff (#4667) and the standard-LSP
  projection (RIPR-SPEC-0198) consume, assembled by the shared pure
  [`app::repair_card_handoff::assemble_repair_card`] authority from
  producer-bound facts. The MCP layer never re-derives readiness, identity,
  currentness, or route state and never reconstructs a card from weaker
  evidence; the card's `repair_card_id` therefore matches the CLI/LSP card
  for the same facts.
- Two transport facts are snapshot-bound instead of request-bound, because
  ADR 0022 forbids the adapter from launching git per read: the analyzed
  repository head (`git rev-parse HEAD`) and the diff-scoped classified seam
  inventory, each with its evidence-scope dirty-state currentness probe
  (`Current` / `AcceptedDirtyDraft`), are bound when `ripr_refresh` commits
  the snapshot — the adapter's single bounded analysis attempt. A seam is
  retained only when it owner-discriminated binds a snapshot canonical item:
  the seam's finding under the shared [`finding_for_seam`] join — the same
  seam-finding join the CLI `ripr agent card` handoff consumes — names the
  item it was projected from (#7162). The seam's content-hash gap id never
  appears on produced findings (producers mint `gap:<lang>:…` identities),
  so the join runs on the finding identity, never on id-string equality
  across the two schemes. Owner discrimination and the ambiguity refusal
  ride along from the shared authority: a gap id shared with a sibling owner
  still never credits this seam with another seam's item. Binding is not
  projection — the item binds even when the finding projects no witness,
  exactly like the CLI card whose witness is optional.
  Any binding failure fails the whole refresh attempt with
  `analysis_failed`: the snapshot commits complete — items, findings, head,
  and card seams — or not at all, so the card surface can never silently
  vanish under a served snapshot identity.
- The durable repair-attempt store is plain filesystem state, not analysis:
  it is re-read live at card-read time through the same
  [`latest_attempt_for_seam`] inventory the CLI card producer runs, so the
  card's attempt block matches `ripr agent status` at this moment. An
  unreadable store fails the read closed with `analysis_failed` rather than
  projecting a wrongly empty attempt state. In-memory session transactions
  never ride a card; they stay reachable through `ripr_prepare_repair` /
  `ripr_get_repair_attempt`.
- The next-action command binds the portable root `.`: the host-local
  checkout path is intentionally not projected (ADR 0022), and the display
  string is presentation only, never execution authority.
- The wire document is versioned `ripr-mcp-repair-card-v1` and carries the
  verbatim card, the item identity, the currentness basis (the analyzed head
  plus the commit-time probe), the claim boundary, limitations, and links to
  the snapshot, gap, repair-attempt, and receipt resources.
- Fail-closed states: before the first successful refresh, and for
  snapshots committed before this slice existed (no bound card producers),
  the read fails with `no_snapshot`; during an attempt it reports
  `analysis_in_flight`; a mismatched `snapshot_id` fails with
  `stale_snapshot`; an unknown item fails with `item_not_found`; an item no
  seam owner-discriminated binds fails with `seam_not_found`; an unnameable
  portable workspace identity fails with `identity_unnameable`; a card over
  the detail budget fails with `budget_overflow`; a document over the
  response bound fails with `result_too_large`; an unavailable workspace
  root (the durable store cannot be read) fails with
  `workspace_unavailable`; a card read while the seam inventory of the
  change (the seams that could bind a changed item, #23758) is truncated by
  the seam limit
  (`analyzed < total`) or its completeness could not be established fails
  with `incomplete_inventory` (#9231), ahead of every binding lookup, from the
  same completeness fact the refresh derived for the list/get/prepare
  `seam_inventory_truncated` refusal, so a truncated inventory never ships a
  card with `readiness.repair_ready` true; a snapshot captured under the
  opt-in saved tracked-worktree source (`ripr_refresh` `source: "worktree"`,
  RIPR-SPEC-0211, #7357) binds card producers only when its source custody
  is established (the findings producer and the seam inventory consumed the
  same Rust bytes); otherwise it binds none and fails the same way with a
  detail naming the cause; every card read also re-verifies the captured
  digests of the files its evidence is bound to and refuses with
  `stale_snapshot` (naming the path, remedy `ripr_refresh`) when one changed
  after the refresh (#7357); producer operational failures stay
  `analysis_failed`. Refusal kinds travel under their CLI-pinned wire
  spellings via `AgentCardRefusalKind::as_str()`, so one machine state names
  one refusal on every transport. Unknown tool arguments are rejected at
  the dispatch edge with `INVALID_PARAMS`.
- The card binds the *analyzed* head and the commit-time currentness of its
  snapshot. A post-refresh edit to a file the card's evidence is bound to is
  refused at read time with `stale_snapshot`; a HEAD move or other edit stays
  invisible until the next refresh — the session's existing freshness
  contract. The document's `currentness.basis` states exactly this, and its
  `limitations` carry one short entry for the cross-transport comparison
  rules instead of repeating them on every card (#17485). Unlike the standard-LSP projection
  (RIPR-SPEC-0198), no live-head binding window exists: the MCP adapter
  never re-resolves git state per read, and the document says so.

- The refresh's seam inventory evaluates evidence only for seams that can
  bind a snapshot item: seams in a changed file or owned by a changed gap
  (#9210). Caller-file seams widen the scope but are not evaluated and are
  counted as unevaluated; every seam the card binding and the shared repair
  validator can name is evaluated exactly as before. The classified result,
  with its seam-limit fact (judged on the scoped seams, #23758), is reused only for an identical
  workspace cache key, changed-file set and owner set, so a reuse hit
  returns the completeness fact its cold run derived and any corpus,
  configuration, scope or seam-limit change misses.
- The same classified result is persisted under the cache root
  (`repo-scoped-classified-seams`, #9899) so a new `ripr mcp --stdio`
  process on an unchanged workspace skips the evidence context and the
  per-seam evaluation instead of repeating them (a code-diff refresh on this
  repository: about 60 s to about 24 s, against about 22 s for a second
  refresh in one process). An entry is served only when the full workspace
  cache key and the exact predicate identity embedded in it equal the
  request's and its semantic digest verifies; a missing, damaged, tampered,
  Git-tracked-root, unknown-Cargo-configuration or differently keyed entry
  recomputes exactly what an uncached run computes. A hit rebuilds no
  index, so its file-fact statistics are zero. The floor that remains is the
  shared check analysis itself (the diff pipeline and its two index builds,
  about 22 s here), which this layer does not touch.

## Required Evidence

- Unit controls over the projection: strict resource-template id parsing;
  fail-closed reads for every missing producer fact (no snapshot,
  producer-less legacy snapshot, unbound item, unknown item, stale
  snapshot, in-flight attempt); a truncated or unverified inventory refuses
  the card read with `incomplete_inventory`; the witness-bound card projects the shared
  handoff card verbatim (same `repair_card.v1` schema, seam subject, finding
  identity, analyzed head, nine detail-reference families, null next action
  on a gated route); refusal kinds map onto their pinned wire spellings with
  detail and recovery; an owner-mismatched finding never credits the seam
  with another owner's item; a snapshot refreshed with an explicit `base`
  serves `ripr explain --base <base> <finding>` and
  `ripr check --base <base> --json` detail routes (card and
  `mcp_detail_routes`), while a default-base snapshot keeps the short
  routes (#16981).
- Wire controls: the SDK session discovers all eight tools and five
  templates; the stdio fail-closed control pins the typed pre-refresh
  `no_snapshot` failure for the card tool; the stdio success control
  refreshes the B4 repair-ready fixture, calls `ripr_get_repair_card`,
  and pins `schema_version == ripr-mcp-repair-card-v1` plus inner-card
  equality with `ripr agent card` for the same seam; the truncated-inventory
  stdio control runs a refresh under `RIPR_REPO_EXPOSURE_SEAM_LIMIT=1`,
  expects `incomplete_inventory` for every item and no card, and pins the
  complete-inventory control's `readiness.repair_ready == true` and the CLI
  refusal under the same limit; the inline-version
  recovery control expects the eight-tool surface.

## Non-Goals

- No source edit, test authoring, process launch, or verification or
  mutation command execution; the external client's approval and sandbox
  policy remains authoritative for every command a returned route names.
- No git per read: the analyzed head and currentness are commit-time facts;
  the adapter never re-resolves repository state between refreshes.
- No durable attempt creation or mutation; the card reads the durable store
  through the shared read-only inventory.
- No session-transaction projection on the card; in-memory repairs stay
  behind `ripr_prepare_repair` / `ripr_get_repair_attempt`.
- No adapter-side configuration loading. From #6825 on, the card's seam
  inventory and evidence facts consume the same resolved workspace
  configuration `ripr_refresh` commits with the findings — no provider
  configuration, and no adapter-owned policy decisions anywhere.
- No card re-assembly, readiness re-derivation, or evidence upgrade in the
  adapter; the shared assembly authority is the only card builder.
- No custom LSP request expansion; MCP and LSP remain peers over shared
  producers.
- No support-tier promotion.

## Acceptance Examples

1. A stock MCP client refreshes, lists gaps, and calls
   `ripr_get_repair_card` for one item whose seam owner-discriminated binds
   it: the response carries the verbatim `repair_card.v1` card with the
   seam subject, the analyzed repository head, the commit-time currentness,
   the fix instruction and edit cage, the live durable attempt state when
   one exists, and links to the snapshot, gap, repair-attempt, and receipt
   resources; the same document answers a
   `ripr://repair-card/{canonical_id}` resource read.
2. The same client refreshes a workspace whose evidence changed after the
   snapshot: the card still binds the analyzed head and the commit-time
   currentness of its snapshot, and the document's limitations name that
   contract instead of silently rebinding to live state.
3. A card read for an item whose finding names a different gap owner fails
   closed with `seam_not_found`; a card read before any refresh, or against
   a snapshot committed before this slice, fails closed with `no_snapshot`.
4. A refresh whose seam-inventory or currentness binding fails fails the
   whole attempt with `analysis_failed` and commits no partial snapshot.

## Test Mapping

- `crates/ripr/src/mcp/repair_card/tests.rs` — resource id parsing,
  fail-closed producer facts, the witness-bound shared card projection,
  refusal wire spellings, the shared-join binding rule (producer-shaped
  binds, witnessless binds, unambiguous-claim retention), and the
  owner-discrimination binding rule.
- `crates/ripr/src/mcp/protocol/tests.rs` +
  `crates/ripr/src/mcp/server_tests.rs` —
  descriptors, output schema, instructions, status surface lists, failure
  vocabulary, dispatch-edge rejections, and pre-refresh typed failures.
- `crates/ripr/tests/mcp_sdk.rs`, `crates/ripr/tests/mcp_stdio.rs` —
  hosted wire interop controls, including the post-refresh
  `get_repair_card_after_refresh_matches_cli_agent_card` success path and
  the `resource_reads_match_tools_after_refresh` card tool/resource
  parsed-document-equality control (#7145).

## Implementation Mapping

| Surface | Responsibility |
| --- | --- |
| `crates/ripr/src/mcp/repair_card.rs` | card document projection over the committed snapshot, snapshot commit-time producer binding (head, seam inventory, currentness probes), owner-discriminated seam-to-item binding, refusal wire-spelling mapping |
| `crates/ripr/src/mcp/workspace.rs` | snapshot `findings` and `card_producers` fields; `bind_snapshot_card_producers` inside the one bounded refresh attempt |
| `crates/ripr/src/mcp/protocol.rs` | tool/resource-template descriptors, output schema, instructions, status surface lists, failure vocabulary extension |
| `crates/ripr/src/mcp/server.rs` | dispatch arm and resource read for the card tool/template |
| `docs/interop/mcp.md`, `docs/adr/0022` (Slice D note) | operator-facing surface and authority boundary record |
| `docs/specs/README.md` + `.ripr/traceability.toml` | spec registration and test traceability |

## Metrics

- `mcp_tools` (8) and `mcp_resource_templates` (5) on the slice surface
- typed pre-refresh failure control on the wire for the card tool (target:
  `no_snapshot`)
- zero cards assembled outside the shared `assemble_repair_card` authority
  (negative invariant)
