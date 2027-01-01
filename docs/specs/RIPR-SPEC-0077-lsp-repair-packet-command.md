# RIPR-SPEC-0077: LSP Repair Packet Command

Status: proposed

Owner: product / swarm

Created: 2026-06-11

Linked proposal:

- None yet

Linked ADRs:

- None yet

Linked plan:

- None yet

Linked issues:

- None yet

Linked PRs:

- None yet

Support-tier impact:

- None. This spec adds `ripr.collectRepairPacket` as a new LSP
  `executeCommand`. No existing contract is modified. No language,
  surface, or evidence class is promoted to a stronger support tier.
- Claim boundaries remain governed by the canonical ledger in
  [support tiers](../status/SUPPORT_TIERS.md); nothing here promotes a tier.

Policy impact:

- None. The command is advisory-only. It reads existing artifacts
  (`actionable-gaps.json`, `gap-decision-ledger.json`) and returns a
  structured packet. No new files are written.

## Problem

Coding agents reading repair instructions from raw reports face two
problems: the reports are large (full repo exposure or gap ledger) and
the agent must reconstruct the bounded cage itself (edit-surface, verify
command, receipt command, must-not-change) from scattered fields. An
agent without a bounded cage may edit the wrong files or miss the
verification step.

## Behavior

`ripr.collectRepairPacket` is a new LSP `executeCommand` that:

1. Resolves the target gap from an optional `gap_id` argument (first
   argument is an object with an optional `gap_id` string field). If
   `gap_id` is absent, `null`, empty or blank, the top actionable gap is
   used. A `gap_id` that is present but not a string (a number, boolean,
   array or object) is rejected with InvalidParams naming `gap_id`; it never
   falls back to the top gap. A string `gap_id` that
   `actionable-gaps.json` does not hold is looked up in the gap ledger, and
   when neither holds it the result is the sentinel naming that gap, never
   another gap's packet.
2. Reads `target/ripr/reports/actionable-gaps.json` (preferred) or
   falls back to `target/ripr/reports/gap-decision-ledger.json`.
3. Validates that the packet is complete: `canonical_gap_id`,
   `repair_kind`, `verify_command`, `receipt_command`,
   `allowed_edit_surface` (non-empty), `must_not_change` (non-empty),
   `raw_evidence_refs` (non-empty) all present.
4. Resolves `source_location` from `primary_anchor.file` +
   `primary_anchor.line` — never fabricated. If the line is absent or
   zero, emits `{ "status": "source_location_unresolved" }`.
5. Emits the complete packet on success, or a
   `{ "status": "not_actionable_or_incomplete", "reason": "..." }`
   sentinel when the gap is not actionable or the packet is incomplete.
   Never emits a partial packet.
6. When neither artifact holds a packet (#13636), emits the same sentinel
   with a `reason` that names both artifact paths, says that `ripr check`
   writes neither (so the route below does not make this command answer,
   #16984), and names the per-change CLI route instead:
   `ripr check --root <workspace>` to list the gaps, then the repair start
   `check` prints for one (`ripr repair <id> --root <workspace>` for Rust).
   Both commands name the server's workspace root as a shell-quoted absolute
   path, never the portable `--root .`, because an editor terminal need not
   be open there (#18179). A root the editor could not copy (one carrying a
   quote, backslash or control character) is not printed; the reason says to
   run the same commands from the workspace root instead. It does not point
   at the whole-repo `ripr pilot` or gap-ledger recipes.

### Actionable verification provenance

Passive actionable-gap admission and command-time packet reads use the same
whole-artifact validator. Its verification-source policy agrees with the existing
RIPR-SPEC-0057 projector: exactly `canonical_item.verify_command` or
`related_test_or_observer.name`. The related-target source is the producer's
typed Rust package/test-filter fallback; consumers preserve that source label
and bounded command instead of rewriting it to canonical provenance.

Unknown, missing or nonstring source labels refuse as `malformed_artifact`.
The existing broad before/after repo-exposure snapshot comparison also refuses
as `malformed_artifact`, even if the artifact asserts eligibility. Recognition
uses the existing passive command-word interpretation, so equivalent whitespace
and quoted word spellings cannot bypass this exclusion. Projection
exclusions, unsafe commands, out-of-root paths, and source/corpus currentness
continue to gate the whole artifact, including invalid sibling packets, before
a selected packet is rendered. Genuine fresh production can recover the same
nonempty packet after an unclaimed test changes the corpus.

The shared command-policy predicates are admission metadata, not producer
authentication or execution authority. Cargo test display commands retain their
existing workspace working-directory context; foreign-CWD execution is not
established by provenance admission.

### Python ledger admission

The shared passive and command-time validator preserves producer-issued Python
identities containing literal comparison operators. `<` and `>` are data only
inside the existing balanced inert single-quoted form; double quotes,
backslashes or typographic quotes refuse that allowance. Substitution retains
the same rule. In the command body, semicolons, ampersands, pipes, backticks, NUL
and line breaks remain refused even inside quotes. Redirect destinations retain
the existing `shell_arg` token and workspace-path contract. This is a bounded
display policy, not a shell parser
or permission to execute a command.

Safety and portable-root binding share the producer's one top-level ` > `
stdout split. Quoted operators in identities or destinations are data. The
redirect still requires one final `shell_arg` token under the selected root's
`target/ripr/`; active operators, append/stderr/joined/multiple redirects, extra
tail arguments and escaping paths refuse.

### Portable-root binding decision (#17999)

The binder reads the same unquoted top-level tokens as the payload check and
decides each `--root` spelling fail-closed:

| Spelling | Decision |
| --- | --- |
| `--root .`, `--root ./` (also quoted) | bound to the selected workspace root |
| the selected workspace root itself | kept as written (idempotent re-bind) |
| `--root ./sub`, `--root sub`, another absolute root inside the workspace | withheld |
| a root outside the workspace, `../x`, or `--root` with no value | not payload-safe: left unbound here and refused at gap-artifact ingestion |
| `--root=<path>` (any path, including `.`) | withheld; never rewritten |
| no `--root` | unchanged; producer commands without it (test runners, `ripr outcome`) are workspace-relative, so the binder does not insert one |

A withheld route is not shown: a pasted command with another root would
analyze a different directory than the one the editor display names. `--root`
text inside a quoted argument is data and does not decide anything.

Exactly the ledger producer's operational `python_preview` and
`python_repair_card_unavailable` markers join the existing closed analyzer-kind
set. Recognition preserves actionability gates: a genuine repair card can retain
its bounded preview action, while an unavailable card stays `StaticLimitation`
with its detail, no commands and no agent packet. Unknown kinds and malformed
source provenance still refuse the whole artifact. Python corpus currentness
remains explicitly unavailable under the existing preview/mixed contract;
admission does not authenticate a producer or qualify an editor.

## Non-Goals

- Does not run mutants, execute tests, or modify any file.
- Does not replace `ripr.collectContext` or the gap-decision-ledger
  packet commands.
- Does not expose limitation or advisory metadata beyond the
  `limits_note` field.

## Required Evidence

- `actionable-gaps.json` or `gap-decision-ledger.json` in
  `target/ripr/reports/` (written by `ripr check`).

## Inputs

- Optional `gap_id` in the first argument object.
- `target/ripr/reports/actionable-gaps.json` (preferred).
- `target/ripr/reports/gap-decision-ledger.json` (fallback).

## Outputs

Complete packet (when actionable and complete):

```json
{
  "schema_version": "0.1",
  "tool": "ripr",
  "kind": "repair_packet",
  "canonical_gap_id": "gap:rust:pricing-boundary",
  "language": "rust",
  "repair_kind": "add_boundary_assertion",
  "source_location": { "file": "src/pricing.rs", "line": 42 },
  "allowed_edit_surface": ["tests/pricing.rs"],
  "verify_command": "ripr agent verify --root <root> --json",
  "receipt_command": "ripr agent receipt --root <root> --json",
  "must_not_change": ["Do not infer actionability from raw static class."],
  "raw_evidence_refs": [...],
  "confidence": "static_only",
  "limits_note": "Static evidence only; advisory, not a gate decision."
}
```

When `receipt_command` is a `ripr receipt write` that records
`--status not_run`, the packet also carries `receipt_status_step`: how to change
the status to the outcome of the verify command before running it.

Not-actionable / incomplete sentinel:

```json
{
  "schema_version": "0.1",
  "tool": "ripr",
  "kind": "repair_packet",
  "status": "not_actionable_or_incomplete",
  "reason": "<from the completeness gate>"
}
```

## Acceptance Examples

1. No current analysis snapshot → `analysis_snapshot_stale` sentinel (no
   packet). A current snapshot with no artifact on disk →
   `not_actionable_or_incomplete` sentinel whose `reason` names both
   artifact paths and the `ripr check` route (Behavior item 6; no packet).
2. Actionable-gaps.json with missing `receipt_command` → sentinel with
   `status: "not_actionable_or_incomplete"`.
3. Well-formed actionable-gaps.json → full packet with real integer
   `line`, non-empty `allowed_edit_surface`, non-empty
   `must_not_change`, non-empty `raw_evidence_refs`.
4. The server advertises `ripr.collectRepairPacket` in the initialize
   response. RIPR-SPEC-0069 covers the complete command list.
5. `{"gap_id": 42}` → InvalidParams naming `gap_id`, even when a complete
   top packet exists; `{"gap_id": ""}` and `{"gap_id": null}` → the top
   packet.

## Test Mapping

- `crates/ripr/src/lsp/tests.rs::execute_command_collect_repair_packet_no_snapshot_and_no_file_returns_sentinel`
- `crates/ripr/src/lsp/tests.rs::execute_command_collect_repair_packet_without_a_packet_source_names_the_route`
- `crates/ripr/src/lsp/tests.rs::execute_command_collect_repair_packet_incomplete_gap_returns_sentinel`
- `crates/ripr/src/lsp/tests.rs::execute_command_collect_repair_packet_complete_gap_returns_full_packet`
- `crates/ripr/src/lsp/tests.rs::execute_command_collect_repair_packet_registered_in_capabilities`
- `crates/ripr/src/lsp/tests.rs::execute_command_collect_repair_packet_rejects_malformed_gap_id`
- `crates/ripr/src/lsp/tests.rs::execute_command_collect_repair_packet_absent_or_valid_gap_id_returns_packet`
- `crates/ripr/src/lsp/tests.rs::execute_command_collect_repair_packet_unknown_gap_id_never_returns_another_gap`

## Implementation Mapping

- `crates/ripr/src/lsp.rs` — `COLLECT_REPAIR_PACKET_COMMAND` constant.
- `crates/ripr/src/lsp/capabilities.rs` — command registered.
- `crates/ripr/src/lsp/backend/command_handler/dispatch.rs` —
  `CommandHandler::collect_repair_packet` selects a current snapshot.
- `crates/ripr/src/lsp/backend/command_handler.rs` —
  `collect_repair_packet_from_actionable_gaps`,
  `validate_and_render_actionable_gap_packet`,
  `collect_repair_packet_from_ledger`, `repair_packet_sentinel`.
- `crates/ripr/src/output/agent_seam_packets.rs` —
  `validate_agent_gap_record_packet` made `pub(crate)`;
  `allowed_edit_surface_for_gap_route` and
  `gap_record_packet_do_not_do` made `pub(crate)`.

## CI Proof

- `cargo build -p ripr` clean.
- `cargo test -p ripr --lib execute_command_collect_repair_packet` checks
  capability registration, packet selection and refusal paths.

## Metrics

- Gate: all mapped repair-packet tests pass.
- Promote to accepted when the command ships in a tagged release and the
  VS Code extension exercises it end-to-end.

## Failure Modes

- No current snapshot → `analysis_snapshot_stale` sentinel; current snapshot
  but no artifact on disk → sentinel naming the `ripr check` route. Neither is
  an error, and neither is a packet.
- Incomplete packet → sentinel, never a partial packet.
- `source_location` line is zero or absent → `source_location_unresolved`, never fabricated.
