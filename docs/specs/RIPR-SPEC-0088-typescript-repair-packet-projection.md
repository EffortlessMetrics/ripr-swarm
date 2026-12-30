# RIPR-SPEC-0088: TypeScript repair-packet surface projection (0085 §PR8)

Status: proposed

Owner: product / swarm

Created: 2026-06-13

Linked proposal:

- None yet

Linked ADRs:

- ADR 0008 — Rust-native `oxc` parser adoption for the TypeScript adapter

Linked plan:

- `docs/IMPLEMENTATION_CAMPAIGNS.md` — TypeScript evidence-adapter wave

Linked specs:

- RIPR-SPEC-0085 — TypeScript Evidence Adapter Contract. **This spec is PR 8
  of the 0085 campaign.** It depends on RIPR-SPEC-0087 (§PR7), which flips
  `repair_packet_ready: true` by validating a `GapRecord` projected from a
  TypeScript finding. PR 7 computes the `GapRecord` and discards it after the
  boolean decision. PR 8 retains and emits that packet into the operator
  surfaces.

Linked PRs:

- #1150 — PR 7: TypeScript preview→actionable repair-packet (RIPR-SPEC-0087)

Support-tier impact:

- **No tier change.** TypeScript stays `preview_advisory_only`. Projecting the
  full work-packet does not promote the language. The packet carries
  `authority_boundary: "preview_advisory_only"` throughout. TypeScript's support
  tier remains governed by [Support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- Register this spec in `policy/doc-artifacts.toml`, the spec index
  (`docs/specs/README.md`), and `.ripr/traceability.toml`.
- No new crates, binaries, or dependencies. No public-API symbol additions.
- This is an **additive, documented behavior change**: the human and JSON
  outputs grow a new `typescript_repair_packet` sub-section when
  `repair_packet_ready: true`; the LSP surfaces grow verify/receipt copy
  actions for actionable TypeScript findings. No existing field is removed or
  renamed. `schema_version` does **not** bump (additive JSON field in an
  existing preview surface; not a schema contract change).

---

## Problem

RIPR-SPEC-0087 §PR7 flips `repair_packet_ready: true` for a complete-contract
TypeScript finding but immediately discards the `GapRecord` it computed to
decide the flip. The full work-packet (verify_command, receipt_command,
allowed_edit_surface, must_not_change, canonical_gap_id, target test) is
therefore **never visible** to the operator in any surface. The repair-packet
field reads `true` but the work the operator needs to act on it is absent.

PR 8 closes this gap by projecting the `GapRecord` — already built by
`typescript_gap_record_for` — through the **same shared renderer** the Rust
packets use, emitting it into:

- the human-readable output (the `explain` command field-note and the
  `check` human output's TypeScript preview card section);
- the JSON output (`typescript_repair_packet` alongside
  `typescript_preview_card`);
- the LSP hover (a "Repair packet" section when `repair_packet_ready: true`);
- the LSP code-action surface ("Copy TypeScript repair instructions for an AI agent" command).

For a **blocked** (non-actionable) finding the human output names the
limitation and why the packet is not emitted — no partial packet, no implied
readiness.

When the bounded check report renders a named TypeScript/JavaScript limitation's
producer rationale, its safe next action explains that automated
repair does not route this finding. Missing packet fields are diagnostic facts,
not operator inputs. Ask the operator to check by hand whether a test observes
the change, then rerun `ripr check`; do not infer test debt from the limitation
or ask the operator to complete internal packet fields (#8630).

## Non-Goals

- No new language promotion. Preview stays `preview_advisory_only`.
- No mutation execution, no runtime confirmation.
- No new public symbols beyond those needed for the new `typescript_repair_packet`
  JSON field.
- No new validator or completeness check. The only authority is
  `validate_agent_gap_record_packet` (unchanged from §PR7).
- No change to `repair_packet_ready` semantics (§PR7 already set them).

---

## Behavior

### Actionable-case consistency (the `Preview actionability` and card blocks)

For an **actionable** finding (`repair_packet_ready: true`) the existing
`Preview actionability` block and the TypeScript preview card must NOT emit the
incomplete-packet messaging that was written for blocked findings, because it
directly contradicts the complete packet. Specifically, when actionable:

- the `why not actionable:` line is relabeled `why actionable:` and reads as a
  confirmation naming the resolved contract fields (package root, runner, owner,
  oracle target, verify, receipt, edit cage);
- the `repair route:` line is relabeled `repair action:` and names the actual
  repair (the suggested assertion shape / missing discriminator), not the
  blocked-case "project ... only after verify, receipt, evidence refs, and edit
  boundaries are available" text;
- the `evidence needed:` line is omitted entirely (nothing is needed);
- the `Next step` line drops the "; no actionable repair packet is emitted until
  ... available" tail and confirms the packet is complete and names `ripr context --at <finding-id>`; `ripr repair` covers Rust files only (#10682).

The blocked cases are unchanged: they keep `why not actionable`, `repair route`,
and `evidence needed`. The JSON `preview_actionability` object keeps its stable
keys (`why_not_actionable`, `repair_route`, `evidence_needed_to_promote`) for
schema compatibility, but their content reads as actionable when flipped:
`repair_route` is the repair action, `evidence_needed_to_promote` is the empty
string, and `why_not_actionable` is the actionable confirmation.

The JSON `evidence` array is also a user-facing projection. When the shared
validator flips the finding to packet-ready, the rendered evidence array must
replace the pre-flip blocked actionability strings with actionable-reading
strings (`gap_state: actionable`,
`actionability_category: complete_repair_packet`, `why_actionable:`, and
`repair_action:`) while preserving non-actionability evidence and raw evidence
refs. It must not retain the blocked `gap_state: unknown`,
`actionability_category: incomplete_repair_packet`, `why_not_actionable:`,
`repair_route:`, `missing_actionability_fields:`, or non-empty
`evidence_needed_to_promote:` lines for that packet-ready finding.

The context packet's `missing` array uses the same validator-backed projection:
when packet-ready, it omits the provisional preview packet-availability summary
but retains actual missing discriminators and independent limitations. Blocked,
unsupported, or stale-source findings retain their original missing entries.
The projection does not infer a verdict from RIPR stage states or execute tests.

The preview card's fixed `limits` line names no test runner (#19729): it
reads "test runtime", never "Jest/Vitest runtime", so a `node:test`, Mocha
or AVA project is not told the preview lacks a runtime it never claimed to
run. Runner-specific wording belongs to runner-derived fields, not to the
fixed card limits.

### Human output (explain + check human)

For an **actionable** TypeScript finding (`repair_packet_ready: true`):

The human output's TypeScript preview card section gains a
`Repair packet (advisory)` subsection:

```
TypeScript repair packet (advisory)
  canonical gap: gap:typescript:<family>:<fp8>
  source: <owner> at <file>:<line>
  related test: <test_file>::<test_name>
  oracle: <observed_expr> → expected <expected_value>
  verify: <verify_command>
  receipt: <receipt_command>
  edit surface: <test_file>
  must not change:
    - <boundary_item_1>
    - ...
  why actionable: complete-contract TypeScript finding — package root, runner,
    owner, oracle all resolved; no blocking limitation
  authority: preview_advisory_only
```

For a **blocked** finding (`repair_packet_ready: false`):

```
TypeScript repair packet (advisory)
  status: not actionable
  limitation: <why_not_actionable text>
  next capability needed: <evidence_needed_to_promote>
```

`check --format human-full` keeps that blocked note and the full
`Preview actionability` record. `ripr explain` is the user's drill-in, so for a
blocked finding (#18348) it prints the `Preview actionability` block as only
`repair packet ready`, `why not actionable`, any `unlock condition`, and a
`full record:` pointer to `ripr check --format human-full` for the explain run's
own scope options (the same ones its listing command carries; `ripr check` has
no `--from`, so after `explain --from` it re-runs the scope the artifact was
checked against). It drops the preview
card's repeated readiness lines and the blocked repair-packet note (unless that
note carries a non-delegatable target shape), because `next capability needed`,
`evidence needed` and the producer's repair route name analyzer work, not a step
the user takes.
Actionable findings render unchanged.

### JSON output

A new `typescript_repair_packet` key is added to the finding JSON when
`repair_packet_ready: true`:

```json
"typescript_repair_packet": {
  "schema_version": "0.3",
  "source": "typescript_preview_projection",
  "gap_id": "...",
  "canonical_gap_id": "gap:typescript:<family>:<fp8>",
  "language": "typescript",
  "language_status": "preview",
  "authority_boundary": "preview_advisory_only",
  "verify_command": "<verify_command>",
  "receipt_command": "<receipt_command>",
  "allowed_edit_surface": ["<test_file>"],
  "forbidden_files": ["<production_file>"],
  "must_not_change": ["...", "Do not treat preview-language evidence as gate authority."],
  "assertion_shape": "expect(<observed>).toBe(<expected>)",
  "repair_kind": "AddBoundaryAssertion",
  "target_test": "<test_file>::<test_name>",
  "missing_discriminator": "<discriminator>",
  "repair_route": { ... }
}
```

This field is **absent** when `repair_packet_ready: false` (invariant: only
complete packets are surfaced; no partial/implied packet).

### LSP hover

When `preview_actionability.repair_packet_ready == true`, the hover adds a
`## Repair packet` section:

```markdown
## Repair instructions (TypeScript preview, advisory)
Verify: `<verify_command>`
Receipt: `<receipt_command>`
Edit surface: `<test_file>`
Must not change: <n items>
Canonical gap: `<canonical_gap_id>`
Authority: preview advisory only
```

The two commands name the selected workspace root (#4001): `--root .` is bound
to it, and a nested package's verify command changes to that package's
directory under it. A command without `--root` for a root-level package is
shown as recorded, relative to the workspace. A command that is not a safe
payload, or names another root, is replaced by `not shown: the recorded command
cannot be bound to this workspace root`; a withheld verify command also
withholds the receipt command that records it.

### LSP code action

A new code action `"Copy TypeScript repair instructions for an AI agent (advisory)"` is added when the
diagnostic's `data.preview_actionability.repair_packet_ready == true`. The LSP
diagnostic producer publishes the validated `typescript_repair_packet` (the same
value as the check JSON field) in `data` exactly when the finding has a ready
packet, and the action builds its clipboard text from that packet: changed code,
missing check, related test, edit surface, assertion shape, must-not-change
list, verify command and receipt command. It uses the existing
`COPY_CONTEXT_COMMAND` mechanism; the text rides in the target's `packet` field.
`ripr: Start Current Repair` runs this action for a TypeScript finding that has
no gap or seam record.

### Route-quality inputs

The `canonical_gap_id` from the projected `GapRecord` is included in the JSON
output so it is available to route-quality analysis without requiring a
separate projection step. This is additive — the field already exists in
`typescript_repair_packet` above.

---

## Required Evidence

- `fixtures/ts_repair_packet_complete` golden (check.json + human.txt) containing the
  full `typescript_repair_packet` JSON field and the human field-note section with
  verify, receipt, edit surface, must_not_change, canonical_gap_id, and authority.
- At least one non-actionable golden (human.txt) with the named limitation section
  (`status: not actionable`, `limitation:`, `next capability needed:`).
- LSP hover integration evidence: `## Repair instructions (TypeScript preview, advisory)`
  section visible when `repair_packet_ready: true`.
- LSP code-action evidence: "Copy TypeScript repair instructions for an AI agent (advisory)" action present
  when `repair_packet_ready: true`.
- All four surfaces built from the same `GapRecord` returned by
  `typescript_gap_record_for` — no parallel projection.

## Reuse invariants

- The `GapRecord` is built once by `typescript_gap_record_for` (already in
  `output/typescript_packet_projection.rs`). It is NOT rebuilt or re-projected
  in a separate function for each surface.
- The human renderer calls shared `agent_seam_packets` helper functions
  (`allowed_edit_surface_for_gap_route`, `gap_record_packet_do_not_do`,
  `forbidden_files_for_gap_record`) — no forks.
- The JSON field `typescript_repair_packet` is built from the same `GapRecord`,
  not a parallel TypeScript-only structure.
- The LSP hover/action surfaces read from `preview_actionability` and
  `typescript_repair_packet` (both in diagnostic data, produced from the
  projected `GapRecord`) — no new LSP protocol changes.

---

## Fixtures

Reuse existing fixtures from §PR7:

- `fixtures/ts_repair_packet_complete` — adds `typescript_repair_packet` JSON
  field and the human-output `Repair packet (advisory)` section. Golden changes
  are **additive** (new section in human.txt, new JSON field in check.json);
  bless with reason `"RIPR-SPEC-0088 §PR8: actionable TS packet now surfaced"`.
- `fixtures/ts_static_limit`, `fixtures/ts_no_verify_command` (and other
  non-actionable fixtures) — human output adds
  `TypeScript repair packet (advisory)\n  status: not actionable\n...` for the
  blocked case. Golden changes bless with
  `"RIPR-SPEC-0088 §PR8: named limitation surfaced for blocked TS packet"`.

---

## Acceptance Examples

### Actionable TypeScript finding — human output

```text
input:  fixtures/ts_repair_packet_complete (repair_packet_ready: true)
output (human):
  TypeScript repair packet (advisory)
    canonical gap: gap:typescript:predicate:xxxxxxxx
    source: applyDiscount at src/pricing.ts:42
    related test: src/pricing.test.ts::applies discount at threshold
    oracle: expect(result).toBeGreaterThan(50)
    verify: npx jest src/pricing.test.ts --testNamePattern "applies discount"
    receipt: ripr receipt write --gap gap:typescript:predicate:xxxxxxxx --verify-command '...' --status not_run --out 'target/ripr/receipts/gap%3Atypescript%3Apredicate%3Axxxxxxxx.json'
    edit surface: src/pricing.test.ts
    must not change:
      - src/pricing.ts (changed production file — test-only edits required)
    why actionable: complete-contract TypeScript finding — package root, runner,
      owner, oracle all resolved; no blocking limitation
    authority: preview_advisory_only
```

### Actionable TypeScript finding — JSON output

```json
{
  "typescript_repair_packet": {
    "schema_version": "0.3",
    "source": "typescript_preview_projection",
    "canonical_gap_id": "gap:typescript:predicate:xxxxxxxx",
    "language": "typescript",
    "language_status": "preview",
    "authority_boundary": "preview_advisory_only",
    "verify_command": "npx jest src/pricing.test.ts ...",
    "receipt_command": "ripr receipt write --gap gap:typescript:predicate:xxxxxxxx ... --status not_run --out target/ripr/receipts/...",
    "allowed_edit_surface": ["src/pricing.test.ts"],
    "forbidden_files": ["src/pricing.ts"],
    "must_not_change": ["src/pricing.ts (changed production file — test-only edits required)", "Do not treat preview-language evidence as gate authority."]
  }
}
```

### Blocked TypeScript finding — human output

```text
input:  fixtures/ts_static_limit (repair_packet_ready: false)
output (human):
  TypeScript repair packet (advisory)
    status: not actionable
    limitation: dynamic_dispatch — static limit
    next capability needed: no further capability information
```

### Blocked TypeScript finding — JSON output

```text
typescript_repair_packet field absent (invariant: no partial packet surfaced)
```

---

## Test Mapping

- `crates/ripr/src/output/human/tests.rs::repo_scoped_typescript_closed_packet_names_scope`
- `crates/ripr/src/output/gap_decision_ledger/tests.rs::check_output_typescript_repair_packet_becomes_agent_packet_gap_record`
- `crates/ripr/src/output/agent_seam_packets_tests.rs::typescript_gap_repair_packet_stays_fail_closed`
- `crates/ripr/src/lsp/tests.rs::typescript_preview_finding_hover_shows_actionability_before_evidence`

Two Python controls exercise the shared first-PR route at the Git root and
below it. The member-root case checks JSON, terminal output and `start-here.md`.

- `crates/ripr/tests/first_pr_nested_preview_project.rs::the_supplied_check_output_selects_the_nested_python_gap`
- `crates/ripr/tests/first_pr_nested_preview_project.rs::an_inherited_ancestor_config_admits_a_member_root_as_check_does`

The following fixtures cover the CLI projections. A live editor exercise
is still needed to confirm the copy action end to end.

```text
fixtures/ts_repair_packet_complete   — complete contract (additive golden)
fixtures/ts_static_limit             — named limitation (additive golden)
fixtures/ts_no_verify_command        — named limitation (additive golden)
```

## One recommended route and consistent card wording (#10709)

For a Python or TypeScript preview gap whose packet the shared validator
accepts, three surfaces agree on one recommended follow-through:

- `ripr check` prints `Recommended follow-through (start the repair):` before
  the gap-bound `ripr agent repair --gap-id ... --phase before` line, and its
  `Safe next action` names that start (under `Next`) as the recommended route
  with the by-hand test edit as the single alternative. When the start is
  withheld (static limit, incomplete run, validator refusal), no route is
  recommended and the by-hand `Safe next action` stands alone.
- `ripr first-pr`'s top-gap `Safe next action` and
  `selected.recommended_repair_command` name one command, built only when
  the ledger record parses as a `GapRecord`, passes
  `validate_agent_gap_record_packet` (which includes a current candidate),
  has a canonical gap id no other record shares, and the ledger's recorded
  analysis outcome is complete (the predicate `check` uses); otherwise the
  field is absent. first-pr judges the ledger record and its recorded
  outcome. It does not establish that the working tree is clean. `check`
  may print the resolved dirty origin as `--base` where first-pr prints
  its own. The start itself still refuses a dirty tree.
  If a start would otherwise be offered and Git places `--root` below
  the repository top level, first-pr omits the command and sets
  `selected.repair_start_withheld` to the same refusal as `ripr check`,
  naming the top level (#15488). An ineligible record gets neither field.
- A TypeScript preview card whose `repair_packet_ready` is `true` no longer
  states "This card is advisory and is not a repair packet."; it says the card
  is an advisory summary and the complete packet is projected separately. A
  card whose packet is not ready keeps the original sentence.

No new validator is introduced: `check` reads the existing
`gap_repair_route_for` result and `first-pr` reads the shared validator and
analysis-outcome predicate, and either one withholds the recommendation when
its input is missing.

## One canonical gap id on every check surface (#17796)

A candidate-current TypeScript-family preview finding that carries a preview
card has no producer `FindingCanonicalGap`, but its content-addressed id
`gap:typescript:<family>:<fp8>` is the id `ripr agent repair --gap-id` and
receipts accept. One accessor, `finding_canonical_gap_id` in
`output/typescript_packet_projection.rs`, returns the producer gap id when
present and this derived id otherwise. Check JSON `canonical_gap_id`, the
human `Gap ID (for scripts)` and `gap id (for scripts)` lines, the GitHub
annotation's `Canonical gap:` (and folded `Also canonical gap:`) text, and the
SARIF `properties.canonical_gap_id` all read it, so the id is never named on
one surface and silently missing on another. A base-side finding has no card
and names no derived id on any surface.

## Implementation Mapping

- `crates/ripr/src/output/first_pr.rs` checks the recommended command in
  `top_gap_from_record` before applying `subdirectory_root_refusal`.
- `crates/ripr/src/output/human/sections.rs` renders the field note with
  `push_typescript_repair_packet_field_note`.
- `crates/ripr/src/output/json/report.rs` builds the packet object with
  `typescript_repair_packet_json`.
- `crates/ripr/src/lsp/hover.rs` renders the hover section with
  `push_ts_repair_packet_section`.
- `crates/ripr/src/lsp/actions.rs` selects the copy target with
  `typescript_repair_packet_target`.

## Metrics

- `typescript_repair_packet_projection_surfaces_count` — number of surfaces
  that project the actionable GapRecord. Currently 4: human field-note, JSON
  `typescript_repair_packet` field, LSP hover section, LSP copy code action.
- Binary golden contract: `fixtures/ts_repair_packet_complete` check.json contains
  `typescript_repair_packet` field; all non-actionable fixture human.txt files
  contain the named limitation section.
- Authority boundary unchanged: all four surfaces carry
  `authority_boundary: preview_advisory_only`; TypeScript remains `preview`.

## Advisory unknown findings in the first-pr ledger (#12930)

The check-output ledger retains a TypeScript or JavaScript preview finding as
an advisory static limitation when its classification is `weakly_exposed` or
`static_unknown`, no repair packet is present, `repair_packet_ready` is explicitly
false, and the producer provides a nonempty reason. An `already_observed` state
is excluded. The record preserves the original language and reason; it provides
no repair route, verification command, receipt, or gate/agent/badge authority.
Unknown language, missing explanation, and exposed/no-path findings do not enter
this limitation route.

This prevents a valid unknown finding from disappearing into an empty ledger
and an ineffective regeneration instruction. It does not establish whole-corpus
currentness: first-pr retains `source_currentness_unavailable` where required,
now with the actual limitation attached.

## JavaScript producer identity (#16581)

The TypeScript-family adapter analyzes TypeScript and JavaScript through one
producer. Repair-packet projection (`GapRecord.language`), the rendered
`typescript_repair_packet.language`, check-output ledger reconstruction
(repair-packet and no-action), preview receipt routing, and gap-bound packet
rendering, first-pr gap selection (including its language label and the evidence/why wording) and the PR-comment package-root confinement preserve the producer language (`typescript` or `javascript`) instead
of collapsing JavaScript to TypeScript. A repair packet whose language disagrees
with its finding's language is refused (fail closed) rather than normalized. The
canonical gap namespace stays `gap:typescript:` for the whole family, including
identities the ledger reader synthesizes when the input omits
`canonical_gap_id`; readiness, authority boundary, support tier and schema
versions are unchanged, and TypeScript output is byte-identical.

Regression mapping:

- `typescript_packet_projection::tests::gap_record_preserves_typescript_family_language`
- `gap_decision_ledger::tests::check_output_typescript_family_no_action_preserves_language`
- `gap_decision_ledger::tests::check_output_typescript_family_repair_packet_preserves_language`
- `agent_seam_packets_tests::javascript_gap_repair_packet_renders_through_shared_builder`
- `first_pr::tests::javascript_gap_record_is_selected_with_javascript_wording`
- `review_comments::tests::typescript_review_verify_uses_the_confined_package_root` (runs for TypeScript and JavaScript records)

Check JSON source-subject stamps also include the source anchors of these
retained records. Their file digests bind the observed source bytes even when
parsing or reach is limited; they do not establish corpus currentness, a
completed analysis, or repair authority. Existing source-file digests remain
unchanged. The eleven affected JSON goldens retain identical findings and
verdicts, with only this provenance added or expanded.

Regression mapping:

- `gap_decision_ledger::tests::check_output_typescript_family_unknown_preserves_advisory_limit`
- `first_pr_run_chain::run_chain_retains_javascript_unknown_as_advisory_limitation`
- `first_pr_run_chain::run_chain_retains_typescript_unknown_as_advisory_limitation`
