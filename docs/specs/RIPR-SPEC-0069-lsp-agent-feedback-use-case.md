# RIPR-SPEC-0069: LSP / Agent Feedback Use Case

Status: proposed

Owner: product / swarm

Created: 2026-06-06

Linked proposal:

- None yet

Linked ADRs:

- None yet

Linked plan:

- [use-case implementation plan](../../plans/use-case-specs/implementation-plan.md) (historical mapping)
- [Current execution plan](../../plans/rust-one-shot-evidence-to-repair.md) (RIPR-PLAN-0062)

Linked issues:

- None yet

Linked PRs:

- None yet

Support-tier impact:

- None. This spec writes the user-facing contract for the existing
  `ripr lsp --stdio` surface and its agent-facing packets. It
  promotes no language, surface, or evidence class to a stronger
  support tier. Preview evidence shown through the LSP stays
  advisory under the canonical boundary in
  [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- Register this spec in `policy/doc-artifacts.toml`.
- Nothing new beyond the spec itself: no new crate, binary,
  dependency, parser, runtime executor, LSP server, artifact type,
  or workflow.

## Problem

The LSP sidecar already exists as mechanism: `serve_stdio` in
`crates/ripr/src/lsp.rs`, workspace diagnostics
(`lsp/diagnostics.rs`, `workspace_diagnostic_batches`), code actions
(`lsp/actions.rs`), gap-artifact validation (`lsp/gap_artifacts.rs`),
hover (`lsp/hover.rs`), and snapshot state (`lsp/state.rs`). What is
missing is the product contract that says what this surface is for
and what it must refuse to offer.

The framing decision this spec records: the LSP surface is an
**agent cockpit first, human editor decoration second**. Squiggles
and hovers are projections; the product is the bounded, copyable
packet an agent can act on safely.

The user question this surface owns:

```text
What is the first safe bounded action
an agent should take in this workspace?
```

Without a written contract, the LSP can drift into decoration-only
output (pretty diagnostics with no bounded next step) or, worse,
into offering repair actions whose edit boundaries were never
established.

## Behavior

### Surface

`ripr lsp --stdio` serves a saved-workspace model over
`tower-lsp-server`. Diagnostics come in three closed kinds, selected by the
explicit LSP diagnostic profile:

- finding-based diagnostics (`actionable` by default; `full` preserves the
  audit/debug projection);
- seam grip-class diagnostics (configurable via
  `enable_seam_diagnostics`, default on
  (`DEFAULT_LSP_SEAM_DIAGNOSTICS = true` in
  `crates/ripr/src/config.rs`); opt out via the
  `seamDiagnostics: false` initialization option or repo config; a
  seam-walk failure downgrades to "no seam diagnostics this
  refresh", never a hard failure);
- `GapRecord` projections from validated gap artifacts.

When stdin is a terminal rather than an editor pipe, `ripr lsp` writes a
one-line stderr hint (it is a language server started by an editor; Ctrl-D
exits) before serving. The hint never touches stdout, so the LSP stream is
unchanged, and an unwritable stderr is ignored.

[RIPR-SPEC-0009](RIPR-SPEC-0009-defaults-first-adoption.md) defines bounded, saved-workspace feedback as the editor default.
This contract specifies how diagnostics and commands expose that evidence.

The server advertises these eight commands in the LSP initialize response
(`executeCommandProvider.commands` in `crates/ripr/src/lsp/capabilities.rs`):

- `ripr.refresh`
- `ripr.collectContext`
- `ripr.collectEvidenceContext`
- `ripr.collectWorkspaceStatus`
- `ripr.collectRepairPacket` (RIPR-SPEC-0077)
- `ripr.collectTopLimitation`
- `ripr.collectReceiptStatus` (RIPR-SPEC-0081)
- `ripr.showRelatedTest`

Client commands are negotiated separately (RIPR-SPEC-0129 and
RIPR-SPEC-0143). For example, the VS Code client registers
`ripr.copyContext`, `ripr.copyAgentPacketCommand`,
`ripr.copyAgentBriefCommand`, `ripr.copyBeforeSnapshotCommand`,
`ripr.copyAfterSnapshotCommand`,
`ripr.copyAgentVerifyCommand`, `ripr.copyAgentReceiptCommand`,
`ripr.copySuggestedAssertion`, `ripr.copyTargetedTestBrief` and
`ripr.openRelatedTest`. The client advertises its supported set through
`RIPR_CLIENT_COMMANDS` in `editors/vscode/src/client.ts`. The server offers
a client command only when the session advertises it. A change to the
server command set requires an amendment to this contract. The commands
read workspace evidence, navigate or copy text. They do not edit source.

First-useful-action integration is projection-only:
`target/ripr/reports/first-useful-action.json` is consumed
read-only. The LSP server validates the artifact
(`lsp/gap_artifacts.rs`) and projects it into hover and
diagnostics; the status-bar rendering is the VS Code extension
client's surface (`editors/vscode/src/client.ts`), not the LSP's.
Neither generates a new report nor performs source edits.

```text
The user should be able to answer:
- What is the first safe bounded action here?
   -> one repair packet with edit boundaries, or one named
      limitation when no repair is safe.
- Is this analysis current?
   -> runtime status; stale snapshots say so before any
      repair work is assigned.
- What may I touch, and what must I not change?
   -> allowed_edit_surface and must_not_change on every
      actionable packet.
- How do I verify and receipt the attempt?
   -> copyable verify command and receipt command.
```

### Producer-owned finding coordinates

Diagnostic `data.line_level` carries producer-owned precision into hover coverage
and same-kind ordering (#6799). Coarse Rust origins, seams and gap records are
line-level; exact origins and nonempty fallback expression spans are precise.
A precise span equal to the display cap (`0..120`) stays half-open and cannot
reach unrelated text beyond its endpoint.
A precise range is capped at that display width. When a single-line
expression is longer, its finding diagnostic also carries
`data.hover_end_character`, the expression's true end in the negotiated
encoding, so hover still covers the expression's tail but not the text after
it. Older diagnostics without this
optional boolean retain whole-line behavior only for a zero-width range.
A withheld-findings marker takes both its range and its `line_level` from the
finding it is anchored on. An empty range is line-level whatever its origin.
The additive field does not change `data.schema_version` or source coordinates.

Rust finding origins use captured analysis bytes, not a later filesystem read.
Editor rows end at LF, CRLF or bare CR; the analyzer's recorded rows end at LF.
For a file containing a standalone CR, a current parser anchor that matches the
captured facts and expression bytes within its recorded analyzer row selects
the expression's editor row. The origin stays coarse and zero-width in every
encoding; numeric LSP projection renders that row's whole-line range. Exact
standalone-CR columns are not admitted. LF/CRLF exact spans remain unchanged.

Missing, stale, lexical-fallback or invalid anchors retain only the first editor
row of the recorded analyzer row. A trailing LF also creates an empty analyzer
row: removed-only evidence at that EOF coordinate maps to the terminal editor
row, including when an earlier bare CR shifts editor row numbers. Absent input
or an analyzer row beyond EOF retains the missing-input refusal. A duplicate
expression on an earlier editor row cannot override a valid parser byte anchor.

### What the LSP must expose

For the agent-cockpit contract, the surface must expose:

- the first useful repair packet (when one is safely derivable);
- the top named limitation when no repair is safe;
- runtime status (fresh versus stale snapshot; stale status routes
  to `ripr.refresh` before repair work is assigned);
- `allowed_edit_surface` on every actionable packet;
- `must_not_change` on every actionable packet;
- a verify command;
- a receipt command;
- a copyable packet (`ripr.copyAgentPacketCommand` and
  `ripr.copyAgentBriefCommand`) so the agent leaves the editor with
  the full bounded brief, not a paraphrase.

Diff-scoped finding diagnostics additionally expose a producer-owned
discriminator witness when one is available. The witness carries the exact
changed expression and before/after facts, expected sink, named missing
discriminators, producer-identified test fix site, current oracle, exact
oracle source location when available, explain command, confidence basis, and
named limitations. The same typed witness is projected into diagnostic data,
hover, context packets, and copy-context actions without renderer-specific
derivation.

The typed witness must round-trip through its own JSON representation,
including when `limitations` is empty and omitted. An absent `limitations`
field decodes as an empty array; explicit `null` or a malformed array is
rejected. Optional facts retain present values, including empty strings and
zero confidence. On `DiagnosticWitness`, `DiagnosticFixSite`, and
`DiagnosticConfidence`, absent or `null` optional fields decode as unavailable
and serialize as omitted fields. Nested fact types keep their existing JSON
representation; the reader does not invent missing evidence.
This compatibility is tested inside the complete context packet produced by
the public renderer. Unknown optional witness properties must not prevent
reading known evidence, but the typed witness does not retain them for
reserialization. Forwarders must keep the opaque JSON document to retain
extensions. Unknown limitation kinds retain their producer-supplied kind and
detail strings. The existing envelope shape is a compatibility control; its
null-witness documentation correction remains owned separately by #5082.

The server also emits the versioned `ripr/analysisStatus` notification and
returns the same `analysis_status` object from `ripr.collectWorkspaceStatus`.
Its stable fields are:

```json
{
  "schema_version": "0.1",
  "kind": "analysis_status",
  "attempt_id": "7",
  "state": "failed",
  "reason": "did_save",
  "requested_scope": "interactive",
  "snapshot_id": "snapshot:6",
  "last_success_snapshot_id": "snapshot:6",
  "current_input_identity": "input:<current-input-fingerprint>",
  "last_success_input_identity": "input:<snapshot-input-fingerprint>",
  "last_success_age_ms": 1234,
  "run_status": "stale",
  "failure": { "kind": "base_unresolvable", "message": "bounded detail", "next_step": "bounded step" },
  "pending": false,
  "retry_command": "ripr.refresh",
  "repair_actions_available": false,
  "root_state": "selected_single_root",
  "effective_root": "<selected-workspace-root>",
  "candidate_roots": [],
  "root_input_identity": "root:<selected-workspace-root>",
  "root_detail": null,
  "root_recovery_route": "refresh",
  "input_authority": {
    "configuration_state": "valid",
    "repository_config_source": "<root>/ripr.toml",
    "session_options_present": true,
    "current": {
      "input_identity": "input:<current-input-fingerprint>",
      "root_identity": "root:<root-fingerprint>",
      "effective_root": "<selected-workspace-root>",
      "requested_base": "origin/main",
      "resolved_base": "<resolved-commit>",
      "mode": "draft",
      "profile": "actionable",
      "enabled_languages": ["rust"],
      "manifest_identity": "<manifest-fingerprint>",
      "lockfile_identity": "<lockfile-fingerprint>",
      "analyzer_version": "<ripr-version>",
      "schema_version": "lsp-analysis-input-v1"
    },
    "last_success": {
      "input_identity": "input:<snapshot-input-fingerprint>"
    }
  }
}
```

`state` describes the current attempt, while `snapshot_id` identifies the
last retained analysis. A failed, cancelled, or superseded attempt never
replaces that snapshot and sets `run_status` to `stale` (or `no_snapshot` if
there is no completed snapshot). The notification is the typed authority for
attempt health and stale/failure state; `window/logMessage` remains
human-readable diagnostic output. A successful typed status may still be
followed by the completion log, which provides rich counts such as actionable
gap artifacts and enabled languages for clients that project those details. A
completion log must not override a typed failed, cancelled, or superseded
state. Timing and queue fields belong only in this health surface, never in
diagnostic or semantic gap identities.

`failure.message` is cut at 240 characters, so a remedy at its end can be lost.
`failure.next_step` is one bounded step that can work in this repository, which
the server chooses from its Git facts: commit once, clear or set
`ripr.baseRef`, correct `analysis.base_ref`, or open a folder inside a
repository. It is null when those facts name none. A client shows it in place
of its own advice, and claims retained evidence only when `snapshot_id` is set.

`current_input_identity` identifies the effective root, saved-workspace
revision, repository and session configuration, requested/resolved base,
language/profile selection, relevant Cargo manifest and lockfile content,
analyzer version, and identity schema used by the current request. The value
is an opaque stable fingerprint; it does not expose configuration contents or
absolute paths. `last_success_input_identity` is the corresponding producer
identity stored on the retained snapshot. They must differ visibly when a
newer request has different inputs, even while the last-good snapshot remains
available for stale inspection.

`input_authority` is the bounded recovery view for the same producer-owned
identity. It exposes configuration source presence and the non-secret input
components needed to diagnose a stale or invalid session; it does not expose
repository configuration text. `current` is null while configuration is
invalid or no effective root is selected. `last_success` remains the retained
snapshot's exact input view when one exists, and an invalid or changed current
input must not make that retained view authorize current repair actions.

The server owns one explicit workspace-root state for each session. A single
valid `workspaceFolders` entry is selected; a valid `rootUri` is the
compatibility fallback when workspace folders are absent. Multiple workspace
folders, invalid or inaccessible roots, and removal of the selected root are
typed states that publish no ordinary repair diagnostics and suppress repair
actions. The server advertises `workspace/didChangeWorkspaceFolders` support,
invalidates scheduler generations and retained snapshots when root authority
changes, and verifies projected diagnostic and related-information URIs remain
inside the selected root. Absolute checkout spelling participates in the
session root input identity but never changes canonical semantic gap identity.

"Repair packet" here is the canonical RIPR-SPEC-0061 contract, not
a separate LSP shape. A complete packet carries the full
RIPR-SPEC-0061 field list — `packet_id`, `canonical_gap_id`,
`repair_kind`, `target_test_shape`, `related_test_or_observer`,
`verify_command`, `receipt_command`, `confidence`,
`must_not_change[]`, `allowed_edit_surface[]`, and structured
`raw_evidence_refs[]`. The bullets above name the fields this
surface enforces on every offer; the packet contract itself is
owned by RIPR-SPEC-0061 and is not restated or narrowed here.

`lsp/gap_artifacts.rs` already validates that an actionable packet
must carry `allowed_edit_surface` and `must_not_change`; this spec
makes that the product rule for every action the LSP offers, not
just artifact ingestion.

### Fail closed

- No complete packet -> show the named limitation, not a repair
  action. Missing fields are listed by name (for example:
  `missing_actionability_fields: verify_command, receipt_command,
  must_not_change`).
- Preview evidence (TypeScript/Bun, Perl, cross-language) ->
  advisory only; no agent repair packet, no edit surface, no
  receipt synthesis.
- Missing edit surface -> no action. A packet without
  `allowed_edit_surface` and `must_not_change` is context, never an
  instruction.
- Stale or absent snapshot -> refresh-only guidance; a diagnostic
  without a current snapshot offers `ripr.refresh`, nothing else.
- Invalid or unvalidated gap artifact -> rejected with the named
  validation failure; never projected as an actionable diagnostic.
- Missing or ambiguous witness evidence -> retain the named limitation and
  omit the unavailable field. A renderer must not infer an exact assertion,
  target test, or source location from path, line, class, or prose proximity.
- A witness is evidence context only. It never creates an edit action or
  changes gate authority; suggested assertions remain absent until a producer
  supplies a symbol-resolved template.

### Required and forbidden wording

Required wording examples:

- "First safe action: add a boundary assertion near
  `tests/pricing.rs::discount_above_threshold`. Allowed edit
  surface: `tests/pricing.rs`. Must not change:
  `src/pricing.rs`. Verify: `cargo test -p ripr ...`."
- "No safe bounded action: cross-language test target unresolved.
  Route: analysis/cross-language-target-resolution."
- "Editor status is stale; refresh analysis before assigning repair
  work."

Forbidden wording examples:

- "Apply this fix" with no edit boundary attached.
- "This change is fully tested" or any runtime-adequacy claim from
  static evidence.
- Presenting a preview-language hover as a repair instruction.

### Non-claims

The LSP surface does not claim analyzer authority of its own: every
diagnostic, hover, action, and packet is a projection of canonical
actionability (RIPR-SPEC-0061) plus runtime completeness. It does
not re-derive state from raw findings, and an empty diagnostic set
is a scope statement, never an all-clear.

### Empty-scope disclosure (#12416)

When the session outcome is `no_scope`, `no_changed_lines`, or
`no_behavioral_candidates` and the canonical item projection is empty,
agent-facing LSP surfaces must carry the same not-all-clear fact MCP's
`empty_scope_hint` names for committed refreshes, adapted to saved
worktree authority:

- `ripr/listActionableItems` adds `analysis_outcome` (the status payload's
  typed outcome) and, under exactly that gate, a `scope_disclosure` sentence
  naming the cause and the editor base/refresh recovery route. `status` stays
  `ok`; `suppression_disclosure` remains the withheld-findings contract.
- The refresh completion log appends `analysis_outcome={kind}` when typed,
  and emits one deduplicated INFO scope sentence after commit.
- No-evidence hover for those kinds renders the saved-worktree cause sentence
  plus the set-a-base recovery instead of generic analyzed advice.

Named-base cause wording says **saved diff** on LSP surfaces (the editor
analyzes saved bytes) and **committed diff** on MCP committed snapshots only.

### Profile-withholding disclosure (#5276)

The `actionable` profile deliberately excludes the `*_unknown` classes
(`static_unknown`, `infection_unknown`, `propagation_unknown`) from
diagnostics and from `hidden_gaps` (locked by #4418: missing static
evidence is neither a diagnostic nor a gap). That exclusion is unchanged.
When such candidate-current findings exist, every agent-facing surface must
disclose the suppression, so "analysis complete, nothing to do" is never
the only word about a live finding:

- `ripr/listActionableItems` carries `withheld_unknown_count`, a bounded
  `withheld_unknown_findings` list (`finding_id`, `file`, `line`,
  `class`; each id is a valid `ripr.collectContext` `finding_id`),
  `withheld_unknown_truncated`, and a `suppression_disclosure` sentence.
  Withheld findings still never appear in `hidden_gaps` or as
  diagnostics.
- `ripr/analysisStatus` carries `withheld_findings` — `count`, the
  withheld `classes`, and a `recovery_route` naming the
  `diagnostic_profile = "full"` escape hatch — so the status reconciles
  with `analysis_outcome.finding_count` on the wire. No snapshot renders
  `null`; the `full` profile renders a zero count with no route.
- `ripr/analysisStatus` carries `start_here` (#21212): `file`
  (workspace-relative), `line` and `class` of the finding `ripr check` names
  under `Start here`, chosen by the same function
  (`output::human::lead_finding`), in either profile. It is `null` without a
  snapshot, when no finding is current on the candidate side, and when the
  first finding reads `exposed`. It says where to look first; it is not a
  repair route and does not change any class, count or severity. Additive
  field. The VS Code client puts the place in front of the next step on the
  ready, deferred, filtered and static-limit statuses, and leaves a stale or
  degraded status to its recovery.
- `ripr/analysisStatus` carries `unavailable_languages` — typed
  `language`, skipped changed-file `file_count` and `recovery` rows for
  changed files whose language adapter is not enabled or compiled in
  (empty when none). Each row also carries `availability_state` (string,
  the closed `LanguageAvailabilityReport` state such as
  `detected_compiled_disabled` or `not_enabled`; `null` when the language
  is unknown or no configuration is loaded) and `remediation` (array of
  strings, ordered most actionable first; empty when the state has no
  steps or `availability_state` is `null`). `recovery` remains the single
  editor-facing sentence; for an adapter that is not compiled in it is the
  build prerequisite whatever the configured intent, because configuration
  cannot enable it. Additive fields: the status `schema_version` is
  unchanged and consumers ignoring them keep working. The VS Code client
  keeps these rows on every status kind (not only `languageNotEnabled`), so
  Diagnose Setup prints `Language availability (<language>)` beside a
  stale, deferred, cache-limited or partition presentation. Clients without the `riprEditor` integration get one
  bounded `window/showMessage` warning per such language (shown again only
  after the language leaves the set); the VS Code status bar renders the
  typed rows, never the limitation's detail text.
- `ripr/analysisStatus` carries `resolved_findings` (#13636): `count`, at
  most 20 `rows` (`path`, `line`, `expression`, `previous_class`, `class`
  = `exposed`, the related `test` or `null`, and a static
  `text` such as `src/pricing.rs:88: now exposed: a test appears to observe
  the changed behavior`), `omitted`, and `evidence` = `static`. A row names
  a finding that the previous committed snapshot of the same root listed as
  a candidate-current gap (`weakly_exposed`, `reachable_unrevealed`,
  `no_static_path`) and that the new snapshot, matched by finding id, finds
  candidate-current `exposed`. A finding that merely disappears is never a
  row, and neither is one whose finding id changed (for example because
  the changed line moved): the match fails quiet. The set is computed once,
  at snapshot commit, cleared with the snapshot, and read under the same
  guard as the snapshot, so a later commit with nothing moved reports
  `count` 0. `test` is set only when the two snapshots show that test is
  new for the finding (#21624): it has no row (same file and name) in the
  previous snapshot, and a row in the new one that is not proximity-only,
  carries an oracle, records no miss, and alone could read `exposed`
  (strong or medium oracle strength; not weak, smoke, or unknown). A name
  is given when there is exactly one such test, or when there are several
  and the witness-selected test is one of them. No name is given when either
  snapshot lists fewer
  rows than its matched total. A test that was already related is never
  named, also when its assertion was strengthened, because row contents can
  follow the finding's class; a renamed test reads as new. The text states
  the name as "(new related test: `name`)", a fact of the two snapshots,
  not a claim that this test closed the gap: a save that strengthens an
  existing test and adds another cannot be told apart. A doctest is
  matched without the ` (line N)` suffix of its name, so text added above
  the example does not make it new. It is static evidence, not a runtime mutation outcome. The VS
  Code client shows one information message per row set and adds the rows to the status
  detail, so a diagnostic that stops after a saved test reads as progress,
  not a silent failure.
- The pull channel (`textDocument/diagnostic`, `workspace/diagnostic`)
  emits the same one-line disclosure naming the count and the escape
  hatch when items are withheld, and the completion log carries
  `withheld_unknown=N` beside the existing `findings` and `diagnostics`
  counts.

Preview-language withholding (#11296): the same discipline covers Python,
TypeScript and other `language_status = "preview"` findings of a gap class
(`weakly_exposed`, `reachable_unrevealed`, `no_static_path`) that the
`actionable` profile withholds because they carry no producer-backed fix
route. Eligibility is unchanged and fail-closed: nothing is promoted to a
diagnostic, and under `full` such a finding publishes as an `INFORMATION`
diagnostic. Under `actionable` the disclosure is additive: `ripr/analysisStatus`
`withheld_findings` counts them in `count`/`classes` with a separate
`preview_count`; the pull-channel disclosure and the completion log
(`withheld_preview=N`) name them, so `findings=N, diagnostics=0` is never the
only word about a live preview finding. These findings are disjoint from the
`*_unknown` set and remain listed under `hidden_gaps` by
`ripr/listActionableItems`. An `exposed` preview finding is not withheld
evidence and is never counted or marked as "not shown in the editor"
(#13636); `resolved_findings` names one that a saved test turned exposed.

The editor surface must not end on an empty list either. Each file with
withheld preview gap findings carries exactly one passive Hint diagnostic,
code `ripr-diagnostic-preview-withheld`, anchored on the withheld finding of
that file that `ripr check` would lead with (#21212; when the file's withheld
findings span several lines the message ends with `Of these, look at this line
first`), with a `preview:`-prefixed message such as `preview: 1 preview python
finding(s) not shown in the editor; to show them, set diagnosticProfile to
full (VS Code setting `ripr.diagnosticProfile`, or `[lsp] diagnostic_profile =
"full"` in ripr.toml) or run `ripr check``. It carries no finding identity, repair data, witness,
`delivery_eligible` or `preview_actionability`, offers no code action beyond
refresh, and is exempt from the diagnostic delivery budget: it takes no slot
and the eligible-diagnostic caps are unchanged. It exists only under the
`actionable` profile (the `full` profile publishes the real INFORMATION
diagnostics instead), is replaced with the snapshot so it clears when no
withheld preview gap remains, and is withdrawn with the document's other
diagnostics while the buffer is quarantined. Since #13442 a preview-language file
also carries passive per-line Hint rows under the same code (RIPR-SPEC-0076,
RIPR-SPEC-0127); the marker stays one per file and rows share the same 50 cap.

Static-gap withholding (#11798): the same discipline covers every other
candidate-actionable finding of a gap class that the `actionable` profile does
not publish, most visibly a changed Rust function that no test calls, whose
`no_static_path` finding lacks the witness and fix site the profile requires.
The withheld set is therefore generalised to "any candidate-actionable
finding, of a `*_unknown` or gap class, whose canonical group the active
profile does not publish", split into three disjoint shares that sum to the
total: `*_unknown`, preview-language (`preview_count`) and static gap
(`gap_count`). `ripr/analysisStatus` `withheld_findings.count` then reconciles
with the candidate-current share of `analysis_outcome.counts.finding_count`
minus the findings the profile published (a base-side finding, for example the
deleted-line twin of an edited function, is historical context that only the
`full` profile shows and is not a live obligation, so it is not counted as
withheld), and the pull disclosure and completion log (`withheld_gap=N`) name
the static-gap share, so `findings=N, diagnostics=0` is never the only word
about a live finding. Eligibility, severity and which findings publish are
unchanged; the `full` profile publishes these findings today and gets no
marker.

Marker choice: the static-gap disclosure reuses the existing governed
`ripr-diagnostic-preview-withheld` code rather than adding a sibling code. The
catalog entry, budget exemption, per-snapshot cap, snapshot consistency
accounting and refresh-only action routing are all keyed on that code, so
reuse inherits every bound and negative control without a second code that
could drift from them, and a file never mixes preview and non-preview
findings, so one marker per file still holds (per-line preview rows, #13442, are separate
and share the 50 cap). The typed `data.kind`
(`gap_findings_withheld`, limitation `actionable_profile_withheld_gap`)
distinguishes it from `preview_findings_withheld`, and the message differs:
`ripr: N changed-behavior finding(s) with no static test path found or weak
static evidence, hidden by the actionable profile; to show them, set
diagnosticProfile to full (VS Code setting `ripr.diagnosticProfile`, or
`[lsp] diagnostic_profile = "full"` in ripr.toml) or run `ripr check`` (#18817
named the client settings). It uses static vocabulary only, names the count and
the `full` escape hatch, and carries no finding identity, repair data,
witness, `delivery_eligible` or `preview_actionability`; its only code action
is refresh. The code name keeps its historical `preview` spelling; renaming a
governed code is a catalog-breaking change and is not worth it for wording.

Unknown-share marker (#17414): the same per-file marker also covers a
non-preview file whose withheld findings include the `*_unknown` share.
The findings themselves stay unpublished, as #4418 requires; without the
marker a file whose only changed behavior ripr could not classify read clean
in the editor although `ripr check` led with that finding. When every
withheld finding in the file is `*_unknown`, `data.kind` is
`unknown_findings_withheld` (limitation `actionable_profile_withheld_unknown`)
and the message reads `ripr: N changed-behavior finding(s) where ripr could
not tell from reading the code whether tests would notice the change not
shown under the actionable profile; ...`. A file holding both shares keeps
`gap_findings_withheld` and names "unclear static evidence" beside the gap
wording. Bounds, budget exemption and the refresh-only action are unchanged.

## Non-Goals

- No autonomous edits by default. The LSP never modifies source; every command
  today is read-only or copy-only. ADR 0026 and RIPR-SPEC-0320 propose one
  future exception — a guarded, opt-in, test-only assertion replacement — but
  no command emits or applies that edit until a later implementation slice lands.
- No generated test patches. Suggested assertion shapes are
  guidance text, not applied edits.
- No provider integration: no model calls from the LSP, and no
  packet field that requires one.
- No second analyzer: the LSP projects existing reports and
  snapshots; it adds no new analysis truth.
- No new report generation from the first-useful-action
  integration; it remains a read-only projection.
- The `actionable` profile does not publish route-less findings or seam
  diagnostics; `full` remains available for analyzer investigation and audit.
  The separate `enable_seam_diagnostics` setting still controls whether seam
  inventory is computed in the `full` profile.

## Required Evidence

- This spec registered in `docs/specs/README.md` and
  `policy/doc-artifacts.toml`.
- Existing LSP tests (`crates/ripr/src/lsp/tests.rs`,
  `lsp/gap_artifacts.rs` validation tests) mapped to the packet
  contract as implementation slices land.
- Fixture-backed examples for: a complete actionable packet, a
  named-limitation state, a stale-snapshot refresh-only state, and
  a preview-evidence advisory state.

Fail-closed verifier reject list — the surface must refuse to render
these states as an actionable offer:

- a repair action without both `allowed_edit_surface` and
  `must_not_change`;
- an actionable packet missing a verify command or receipt command
  (must surface as `missing_actionability_fields: ...`);
- a repair action derived from preview evidence
  (`language_status = "preview"` or
  `authority_boundary = "preview_advisory_only"`);
- a repair action offered against a stale or absent snapshot
  (refresh-only guidance is the only allowed offer);
- a gap artifact that fails validation projected as a diagnostic;
- a first-useful-action status item synthesized without the
  underlying `target/ripr/reports/first-useful-action.json`;
- an empty diagnostic set presented as "workspace clean" instead of
  a scope statement;
- a server command outside the advertised set or a client command the
  session did not advertise.

The line hover for unpublished findings under the `actionable` profile
(#13440) promises the Inspect finding quick fix with the `full` profile only
when the negotiated client would be offered it: the sentence is derived from
the same client-command decision that gates the code action
(`actions::inspect_finding_quick_fix_offered`, which delegates to the
code-action gate). A client that did not advertise `ripr.copyContext` is told
no executable Inspect finding quick fix is offered; the sentence names only
that quick fix and the `ripr.copyContext` command, makes no claim about
other actions (related-test navigation survives through `window/showDocument`
or `ripr.openRelatedTest`), and promises no availability beyond the client
advertising the command (running or failed analysis still disables Inspect
actions). The hover adds no
actionability or repair data and uses static vocabulary only.

## Acceptance Examples

- An agent connects to `ripr lsp --stdio`, queries diagnostics, and
  invokes `ripr.copyAgentPacketCommand` on the top diagnostic. The
  copied packet names the gap, the allowed edit surface, the
  must-not-change set, the verify command, and the receipt command.
  The agent edits only within the surface, runs verify, then
  receipts.
- The same workspace with an unresolved cross-language target
  yields a hover that names the limitation and its route; no copy
  command produces a repair instruction for it.
- A diagnostic raised before the snapshot was refreshed offers only
  `ripr.refresh`; after refresh the full action set returns.
- A successful snapshot followed by a failed refresh retains its diagnostics
  and inspection context, reports `state: "failed"` with `run_status: "stale"`,
  and suppresses repair actions until a later successful snapshot.
- A human in VS Code sees the first-useful-action title in the
  status bar (rendered by the extension client, sourced read-only
  from `target/ripr/reports/first-useful-action.json`); opening it
  routes to the same bounded packet the agent would copy.
- An actionable-gaps artifact with an empty `allowed_edit_surface`
  is rejected at validation with the named error
  ("actionable packet must carry allowed_edit_surface") and never
  becomes a diagnostic.

## Test Mapping

Run `cargo test -p ripr --lib initialize_result_exposes_existing_lsp_capabilities`
for the advertised server capabilities. `cargo xtask lsp-cockpit-report`
projects the editor surfaces into the repository report.

- Existing feedback surfaces are registered in `.ripr/traceability.toml`.
- `lsp::tests::bare_cr_origin_tests::rust_analysis_origins_project_editor_rows_for_bare_cr`:
  real Rust origins, five line-ending layouts, three encodings and changed disk bytes.
- `lsp::tests::bare_cr_origin_tests::rust_analysis_deleted_eof_origins_keep_the_terminal_editor_row`:
  real context-bearing Git diff-file analysis with removed-only EOF findings,
  an earlier bare CR and LF/CRLF final terminators. Ordinary zero-context
  worktree deletion instead retains the preceding analyzer row's coordinate.
- `analysis::diagnostic_origin::tests::standalone_cr_bounds_untrusted_or_missing_anchors`,
  `standalone_cr_deleted_eof_preserves_the_terminal_editor_row`, and
  `standalone_cr_duplicate_expression_uses_the_parser_anchor`: refusal and identity controls.

- `lsp::tests::actionable_line_hover_promises_inspect_quick_fix_only_to_command_capable_clients`:
  hover guidance matches the code-action gate for command-capable and generic clients.
- `lsp::tests::backend_line_hover_follows_the_negotiated_client_profile`:
  the backend hover path passes the negotiated client profile, not a default.
- `lsp::tests::backend_hover_without_copy_support_does_not_claim_refresh_only_actions`:
  real initialize + hover + code_action controls for a client without copy
  support but with each navigation route; the hover makes no Refresh-only claim.

## Implementation Mapping

- docs/specs/RIPR-SPEC-0069-lsp-agent-feedback-use-case.md — this
  document.
- [use-case implementation plan](../../plans/use-case-specs/implementation-plan.md) — the
  "LSP agent packet" slice: make every offered action carry the
  full bounded packet (edit surface, must-not-change, verify,
  receipt) or degrade to a named limitation, and add the
  reject-list checks to LSP tests.
- Existing mechanism: `crates/ripr/src/lsp.rs` (`serve_stdio`,
  command vocabulary), `crates/ripr/src/lsp/diagnostics.rs`,
  `crates/ripr/src/lsp/actions.rs`,
  `crates/ripr/src/lsp/gap_artifacts.rs`,
  `crates/ripr/src/lsp/hover.rs`, `crates/ripr/src/lsp/state.rs`.
- Finding coordinates: `crates/ripr/src/analysis/diagnostic_origin.rs`;
  numeric range projection: `crates/ripr/src/lsp/position.rs`.

## Metrics

- Packet completeness rate: share of offered actions carrying edit
  surface, must-not-change, verify, and receipt (target: 100% by
  construction once the reject list is enforced).
- Limitation honesty: share of no-action states that name a
  limitation and route rather than rendering nothing.
- Stale-snapshot safety: zero repair actions offered against stale
  snapshots in tests.
- Agent outcome quality (with RIPR-SPEC-0073, a sibling proposed
  spec in this use-case stack): receipt closure or improvement rate
  for packets copied from the LSP surface.
- Promotion rule: move this spec to `accepted` when the closed
  command vocabulary, the packet-completeness rule, and the
  reject-list checks are enforced by LSP tests, and the linked plan
  slice is complete.

## Failure Modes

- Decoration drift: diagnostics ship without bounded packets — the
  packet-completeness metric and reject list make this a named
  defect, not a style choice.
- Boundary erosion: an action offers an edit without
  `allowed_edit_surface` / `must_not_change` — validation in
  `gap_artifacts.rs` plus the reject list fail closed.
- Preview leakage: preview evidence reaches an agent as a repair
  instruction — non-claim fields and the advisory-only rule keep it
  context.
- Stale authority: an agent acts on an outdated snapshot — runtime
  status plus refresh-only guidance route the agent to
  `ripr.refresh` first.
- Vocabulary creep: new commands appear without a spec change — the
  closed command list in this spec is the review checkpoint.
