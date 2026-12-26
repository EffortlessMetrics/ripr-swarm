# RIPR-SPEC-0079: Canonical Receipt Command Contract

Status: accepted

Owner: product-swarm

Created: 2026-06-11

Linked proposal:

- None yet

Linked ADRs:

- None yet

Linked plan:

- None yet

Linked issues:

- #1123 — Receipt → outcome → route-quality loop: canonical receipt_command contract

Linked PRs:

- None yet

Support-tier impact:

- None. This spec defines the canonical receipt command syntax and
  its relationship to agent workflow receipts. The `receipt_command` field
  names the canonical gap receipt writer. No language,
  surface, or evidence class is promoted to a stronger support tier.
- Claim boundaries remain governed by the canonical ledger in
  [support tiers](../status/SUPPORT_TIERS.md); nothing here promotes a tier.

Policy impact:

- Register this spec in `policy/doc-artifacts.toml`.
- No new crates, binaries, dependencies, parsers, runtime executors,
  or LSP servers introduced by this spec. The `ripr receipt write /
  check` front-end (a later PR) will add CLI subcommands to the
  existing binary under the existing workspace shape.

## Problem

A repair packet is only safe to delegate when its `receipt_command`
field names a command that actually writes a receipt with provenance.
When #1123 was filed, two different commands appeared in the same
`receipt_command` slot:

- `ripr agent receipt --root .. --verify-json .. --seam-id .. --json`
  — the agent workflow writer. It reads an agent verify result and records
  the before, after and verify artifact hashes for one seam.

- `ripr outcome --before .. --after ..` — computes before/after
  **evidence movement**, not a receipt. Built by `outcome_command()`
  (`crates/ripr/src/agent/loop_commands.rs:155`). This command was
  mis-placed in the `receipt_command` field of
  `crates/ripr/src/output/agent_seam_packets.rs` (9 occurrences),
  `crates/ripr/src/output/first_pr.rs:3125`,
  `crates/ripr/src/lsp/backend.rs:1502`,
  `crates/ripr/src/cli/commands/agent_gap_packet.rs:52`, and
  `xtask/src/main.rs:77814,79391`.

Without a written contract that names exactly one canonical form,
emitter-alignment PR 2 has no authoritative target, consumers (LSP,
PR summary, review card, gap decision ledger) cannot enforce a
consistent field value, and agents receive contradictory instructions
depending on which surface generated the packet.

This spec writes that contract.

## Behavior

`receipt write` and `receipt check` resolve the workspace root the way `ripr
check` does when `--root` is omitted (#17768): the HEAD binding, the default
receipts directory and a relative `--out` use that root, and `receipt check
--gap` reads the same default location. `--path` and `--ledger` are read as
typed.

### Canonical receipt command

The canonical receipt command is:

```
ripr receipt write --gap <canonical_gap_id> [--packet <packet_id>] \
  --verify-command "<cmd>" --status <verify_status> [--out <path>]
```

| Argument | Required | Description |
| --- | --- | --- |
| `--gap <canonical_gap_id>` | required | Identifies the gap this receipt closes. Must be a `canonical_gap_id` as defined below. |
| `--packet <packet_id>` | optional | Identifies the repair packet the agent acted on. |
| `--verify-command "<cmd>"` | required | The exact shell command that was run to verify the repair (e.g. `cargo test -p ripr`). Quoted. |
| `--status <verify_status>` | required | The outcome of the verify command. See valid values below. |
| `--json` | optional | Print the receipt JSON to stdout. Without it, stdout is one `Wrote <path>` line and the receipt is only in the file (#17769). |
| `--out <path>` | optional | Write the receipt JSON to this path. When omitted, writes to `target/ripr/receipts/<canonical_gap_id>.json` with filename-unsafe characters percent-encoded (see default path portability below). |

The default output path is relative to the process's current directory;
`--root` does not relocate it. Before writing there, the existing default
output tree must resolve within that current directory, including when
`RIPR_CACHE_DIR` is set or `--root` names another directory. Explicit `--out`
paths retain their caller-selected location. This containment check does not
defend against a directory link changed between the check and the write.

The `ripr receipt check` command reads a receipt file and reports
whether it is structurally valid and not stale:

```
ripr receipt check [--gap <canonical_gap_id>] [--path <receipt_path>]
```

When `--gap` is provided without `--path`, `ripr receipt check`
resolves the path from the canonical location
`target/ripr/receipts/<canonical_gap_id>.json` using the same default
path portability rule as `receipt write`.

A structurally valid receipt whose `verify_status` is `not_run` records no
verification yet, so the check message adds the next step: run its
`verify_command`, then rewrite the receipt with `ripr receipt write`, using the
same `--gap`, `--verify-command` and `--out`, and `--status passed` (or
`failed`). The
step names no shell command, so the recorded verify command is never re-quoted.

### Default path portability

Canonical gap ids commonly contain `:`-delimited segments, and `:` is not
valid in a Windows filename. When `--out` / `--path` is omitted, both
`receipt write` and `receipt check` derive the default file name by
percent-encoding the escape character `%` itself and every character that
is unsafe in filenames (`< > : " / \ | ? *` and ASCII control characters)
as `%XX` (uppercase hex of the UTF-8 code point). The encoding is
injective — distinct gap ids never collide on one file name —
deterministic, and applied on every platform, so a colon-delimited gap id
such as `gap:rust:pricing:aabbccdd` resolves to
`target/ripr/receipts/gap%3Arust%3Apricing%3Aaabbccdd.json` everywhere.
The complete relative default path, including `target/ripr/receipts/` and the
`.json` extension, is capped at 260 bytes. If the encoded stem exceeds
the derived filename budget, the path uses a bounded encoded prefix plus `~`
and the lowercase SHA-256 digest of the full canonical ID.
The canonical gap id inside the receipt JSON is unchanged; only its
filesystem representation is made portable. Explicit `--out` / `--path`
values are used verbatim.

### Receipts written by 0.10

ripr 0.10 and earlier wrote the default receipt at the raw gap id,
`target/ripr/receipts/<canonical_gap_id>.json`, creating a directory for
every `/` in the id. When no file exists at the current percent-encoded
path, `receipt check --gap` looks for that 0.10 path so the check reports
what is wrong with the old receipt (it does not record `current_head`)
instead of reporting that no receipt exists. The current path wins when
both exist. The 0.10 path is used only when every component of the id is an
ordinary name (no root, drive prefix, `..`, backslash or control character)
and the resolved file is a regular file inside the resolved
`target/ripr/receipts/` directory; a link that leads out of that directory
is not followed. No id is translated: a receipt written under one gap id is
not found under another, and the not-found message names `--path`.

### Repository HEAD binding

Every receipt written by `ripr receipt write` records the commit returned by
`git rev-parse HEAD` for the process working directory in `current_head`.
The field is populated even when `--current-head` is omitted. If a caller
supplies `--current-head`, it is treated as an assertion and must match the
actual repository HEAD; a plausible but stale SHA is rejected and no receipt
is written. A write outside a Git repository, or against a repository without
a resolvable HEAD, fails closed.

`ripr receipt check` also requires `current_head` and validates it as a
40-character hexadecimal SHA before reporting the receipt structurally valid.
This is format/provenance validation only; the checker does not yet compare a
transported receipt's head with a selected repository root.

`ripr receipt check` also requires the identity fields to name exactly the
record this ripr writes (#14291): `kind` is `"receipt"`, `tool` is `"ripr"`
and `schema_version` is `"0.1"`, the same values the receipt lifecycle reader
requires. Any other value (a future or unknown schema, a number, another
record kind such as an agent receipt, or another tool) is rejected with a
non-zero exit and a message naming the field, the expected value and the next
step. The message echoes the found value only when it is a short printable
string and otherwise names its shape, because the file is untrusted input.
The canonical checker supports only this gap receipt schema.

This is the first provenance floor for the receipt writer. It does not yet
bind the receipt to an analysis artifact, configuration digest, executed
command result, or a repository-root identity that can be checked after the
receipt leaves the invoking process. Those follow-ups remain in #1941 and
#1979.

### `canonical_receipt_command` field rule

Every surface that emits a `receipt_command` field MUST emit the
canonical `ripr receipt write ...` form. The field MUST NOT contain
`ripr outcome ...` or any other movement / outcome command. This
applies equally to:

- agent seam packets (`crates/ripr/src/output/agent_seam_packets.rs`)
- first-PR packets (`crates/ripr/src/output/first_pr.rs`)
- LSP repair packets (`crates/ripr/src/lsp/backend.rs`)
- agent gap-packet command (`crates/ripr/src/cli/commands/agent_gap_packet.rs`)
- TypeScript preview repair packets
  (`crates/ripr/src/output/typescript_packet_projection.rs`, through the
  gap ledger's shared `preview_receipt_write_command`)
- xtask report surfaces (`xtask/src/main.rs`)
- VS Code extension copyable fields
- PR summary and review-card renderers

All surfaces must emit the same command string for the same gap+packet
pair so that an agent or human can copy-paste from any surface and
obtain the same result.

### Valid `verify_status` values

| Value | Meaning |
| --- | --- |
| `passed` | The verify command exited 0 and all checks passed. |
| `failed` | The verify command exited non-zero or a check failed. |
| `not_run` | The verify command was not run (e.g., the agent skipped it). |
| `unknown` | Verify status cannot be determined from available information. |

These values align with the closed outcome vocabulary in
RIPR-SPEC-0073. A `verify_status` of `not_run` or `unknown` caps the
attempt outcome at `receipt_present` / `attempted_no_receipt`; it
never reaches `evidence_improved` or `resolved`.

### `canonical_gap_id` and `packet_id` requirements

A receipt MUST bind to a `canonical_gap_id`. The `canonical_gap_id` is
the stable identifier for the gap as emitted by `ripr` in the gap
decision ledger and repair packets. Its serialization grammar is defined
by RIPR-SPEC-0021 (Canonical Gap Identity): a `gap`-prefixed,
colon-delimited, content-addressed identifier such as
`gap:67fc764ba37d77bd` or `gap:typescript:<family>:<fp8>`. It MUST NOT
be a line-keyed or session-local identifier.

A receipt SHOULD carry a `packet_id`. The `packet_id` is the
identifier of the specific repair packet the agent acted on. When a
`packet_id` is unavailable (e.g., the agent operated outside the
normal LSP/CLI handoff), `ripr receipt write` accepts the gap alone
and records `packet_id: null` in the output JSON, with
`packet_id_available: false`. Consumers MUST treat a receipt with
`packet_id: null` as valid but unlinked; they MUST NOT reject it.

When neither `canonical_gap_id` nor `packet_id` context is available,
`ripr receipt write` returns an explicit error (see Fail-Closed
Behavior). A receipt without a bound gap has no evidential value and
MUST NOT be written.

### Agent workflow receipts

`ripr agent receipt --root <root> --verify-json <path> --seam-id <id> --json`
writes the workflow provenance for one seam. It prints JSON to stdout unless
given `--out`. The repair loop saves its workflow receipt at
`target/ripr/reports/agent-receipt.json`, where `ripr agent status` and
`ripr agent review-summary` read it. See the
[receipt map](../AGENT_DISPATCH_WORKFLOW.md#where-receipts-live).

For a canonical gap receipt, use `ripr receipt write` and validate the
result with `ripr receipt check`. The checker rejects recognized workflow receipts with exit 2 and directs the caller to `ripr agent review-summary` in the workflow root.

### `ripr outcome` is not a receipt command

`ripr outcome --before .. --after ..` computes before/after evidence
movement (`outcome_command()` at
`crates/ripr/src/agent/loop_commands.rs:155`). It MUST NOT appear in
the `receipt_command` field of any packet, report, or surface. It
belongs in a separate `outcome_command` field when that movement data
is needed. The current mis-placements listed in the Problem section are
defects that PR 2 of issue #1123 corrects.

### Fail-closed behavior

| Condition | Required behavior |
| --- | --- |
| `--gap` not provided | Explicit error: "receipt write requires a canonical_gap_id; re-run with `--gap <canonical_gap_id>`". No receipt written. |
| `canonical_gap_id` does not match any known gap in the ledger | Explicit error: "canonical_gap_id not found; verify the gap id with `ripr agent status`". No receipt written. |
| `--verify-command` absent | Explicit error: "receipt requires --verify-command". No receipt written. |
| `--status` absent | Explicit error: "receipt requires --status (passed|failed|not_run|unknown)". No receipt written. |
| `--status` is not a valid value | Explicit error listing valid values. No receipt written. |
| Malformed receipt on `ripr receipt check` | Explicit error: "receipt at <path> is malformed: <reason>". Exit non-zero. |
| Receipt references unknown `canonical_gap_id` on check | Explicit error: "receipt gap_id not found in current ledger (stale or orphan)". Exit non-zero. |

All errors exit non-zero. No silent failure. No false success. The
receipt command is fail-closed: if it cannot write a valid receipt, it
writes nothing and reports the problem.

### Consistency requirement

Every surface that emits `receipt_command` MUST emit the canonical
`ripr receipt write ...` form (see `canonical_receipt_command` field
rule above). A receipt command that varies between the LSP repair
packet, the PR summary, the review card, and the agent seam packet for
the same gap+packet pair is a defect. PR 2 of issue #1123 enforces
this alignment across all emitters and updates golden fixtures.

## Non-Goals

- Does not prove semantic correctness beyond the recorded verify
  command. A receipt records what was run; it does not certify
  the repair is complete or correct.
- Does not make the free-form `--verify-command` an executed or
  producer-authorized command. The current-head check binds only the
  repository revision observed by the receipt writer; command execution and
  result provenance remain separate contracts.
- Does not use mutation-runtime vocabulary. The static-language
  constraint applies: the words `killed`, `survived`, `untested`,
  `proven`, and `adequate` are forbidden in receipt output.
- Does not prove evidence improvement from limited or stale input.
  When evidence is limited or stale, the outcome resolves to
  `unknown` with `reason: limited_input`, not `evidence_improved`.
- Limitations are never repair receipts. A packet that reports a
  static-analysis limitation MUST NOT have a `receipt_command`
  pointing at `ripr receipt write`; the packet is not actionable and
  the `receipt_command` field MUST be absent or null.
- Does not introduce runtime mutation execution, test runner
  invocation, or any non-static analysis step. `ripr` remains a static
  RIPR exposure analyzer.
- Does not define the route-quality report, outcome classifier, or
  attempt ledger hardening — those are PR 5–7 of issue #1123.

## Required Evidence

- A gap repair packet with `canonical_gap_id` present.
- A verify command that was run (or an explicit record that it was
  not run, with `verify_status: not_run`).

## Inputs

`ripr receipt write`:

- `--gap <canonical_gap_id>` (required)
- `--packet <packet_id>` (optional; omission records a null packet ID)
- `--verify-command "<cmd>"` (required)
- `--status <verify_status>` (required)
- `--out <path>` (optional)

`ripr receipt check`:

- `--gap <canonical_gap_id>` (optional if `--path` provided)
- `--path <receipt_path>` (optional if `--gap` provided)

## Outputs

Receipt JSON written to `--out` or `target/ripr/receipts/<canonical_gap_id>.json`:

```json
{
  "schema_version": "0.1",
  "tool": "ripr",
  "kind": "receipt",
  "canonical_gap_id": "crates_ripr_src_lib.rs:error_path:c1a03250",
  "packet_id": "packet-abc123",
  "packet_id_available": true,
  "verify_command": "cargo test -p ripr",
  "verify_status": "passed",
  "current_head": "0123456789abcdef0123456789abcdef01234567",
  "written_at": "2026-06-11T00:00:00Z",
  "limits_note": "Static evidence only. Receipt records what was run; does not certify semantic correctness."
}
```

`ripr receipt check` exits 0 on a valid, non-stale receipt and exits
non-zero on any error, printing a human-readable message to stderr.

## Acceptance Examples

1. `ripr receipt write --gap crates_ripr_src_lib.rs:error_path:c1a03250 --packet packet-abc123 --verify-command "cargo test -p ripr" --status passed` writes a valid receipt JSON to the canonical path and exits 0.
2. `ripr receipt write` with no `--gap` argument exits non-zero with an explicit error message containing "canonical_gap_id".
3. `ripr receipt write ... --status invalid_status` exits non-zero with an explicit error listing valid `verify_status` values.
4. `ripr receipt check --gap crates_ripr_src_lib.rs:error_path:c1a03250` exits 0 when a valid receipt is present.
5. `ripr receipt check --path target/ripr/receipts/nonexistent.json` exits non-zero with an explicit "not found" error.
6. `ripr agent receipt --root . --verify-json target/ripr/workflow/agent-verify.json --seam-id <id> --json` produces a workflow receipt. Passing that document to `ripr receipt check --path` exits 2.
7. No surface emits `ripr outcome ...` in the `receipt_command` field; any such occurrence is a failing test.
8. A long punctuation-containing `canonical_gap_id` writes to the bounded default path and is found again by `ripr receipt check --gap <canonical_gap_id>`.
9. Every `receipt_command` a Rust-route gap ledger (`ripr reports gap-ledger --repo-exposure`) prints is the canonical `ripr receipt write --gap <canonical_gap_id> --verify-command <the packet's verify command> --status not_run`, with no `--out` and no shell syntax. Replaying it as argv writes a receipt that `ripr receipt check --ledger <that ledger> --gap <canonical_gap_id>` accepts as `receipt_ok`. When the row carries typed command routes, its typed receipt route is the same `ripr receipt write` argv with id `ripr:receipt:write` and the default receipt path as its expected write, replacing the legacy `ripr agent receipt` typed route; a typed route that would fail command-spec validation (for example an over-long display) is left out and the row keeps the string route. A row with no verify command carries no `receipt_command`.
10. The canonical checker recognizes a workflow receipt only by the producer's shape: every `verification.commands_run` element is a string, `complete` and `incomplete` outcome statuses pair with an `analysis_outcome` object, and `missing` and `invalid` pair with `null` and an error string. A document that breaks that shape keeps the generic refusal and does not get the `ripr agent review-summary` route. Because `review-summary` reads only `target/ripr/reports/agent-receipt.json`, a workflow receipt checked from any other path names that file as the place to copy it and gets no runnable `review-summary` route.
11. The Python and TypeScript preview ledger commands write to the canonical location. First-pr uses the same canonical filename when synthesizing a command under `--receipts-dir`. A supplied receipt command or explicit file path keeps its destination.

## Test Mapping

Root anchoring — `crates/ripr/tests/cli_smoke/root_anchored_outputs.rs`:

- `receipt_write_and_check_share_the_resolved_root`

Unit tests (app layer) — `crates/ripr/src/app/receipt/tests.rs`:

- `receipt_write_valid_args_writes_json`
- `receipt_write_without_packet_id_records_null`
- `receipt_write_all_valid_statuses_accepted`
- `receipt_write_missing_gap_exits_nonzero`
- `receipt_write_invalid_status_exits_nonzero`
- `receipt_write_missing_verify_command_exits_nonzero`
- `receipt_check_valid_receipt_exits_zero`
- `receipt_check_rejects_foreign_identity_fields` (#14291)
- `receipt_check_missing_file_exits_nonzero`
- `receipt_check_malformed_json_exits_nonzero`
- `receipt_check_missing_required_field_exits_nonzero`
- `receipt_check_invalid_status_in_file_exits_nonzero`
- `receipt_check_no_path_no_gap_exits_nonzero`
- `receipt_out_path_uses_explicit_path_when_provided`
- `receipt_out_path_defaults_to_canonical_location`
- `bounded_receipt_file_stem_caps_the_complete_default_path`
- `bounded_receipt_file_stem_preserves_short_and_percent_boundaries`
- `bounded_receipt_file_stem_handles_multibyte_prefix_boundaries`

Integration smoke tests — `crates/ripr/tests/cli_smoke.rs`:

- `receipt_write_then_check_exits_zero`
- `receipt_write_with_packet_id_smoke`
- `receipt_write_prints_json_only_under_json_flag` (#17769)
- `receipt_write_missing_gap_exits_nonzero_smoke`
- `receipt_write_invalid_status_exits_nonzero_smoke`
- `receipt_check_missing_file_exits_nonzero_smoke`
- `receipt_help_exits_zero_smoke`
- `agent_receipt_requires_workflow_inputs_smoke`
- `agent_receipt_writes_one_seam_handoff_json`
- `receipt_default_long_gap_path_round_trips_smoke`

Ledger round trip — `crates/ripr/tests/receipt_ledger_round_trip.rs`:

- `rust_ledger_receipt_command_writes_a_receipt_the_ledger_check_accepts`

Workflow receipt recognition — `crates/ripr/src/output/agent_receipt/tests.rs`:

- `workflow_receipt_recognition_follows_producer_shape`

0.10 receipt lookup — `crates/ripr/tests/cli_smoke/receipt_legacy_nested.rs`:

- `receipt_check_gap_explains_a_0_10_receipt_for_a_rust_gap_id`
- `receipt_check_gap_finds_a_0_10_receipt_under_a_linked_target`
- `receipt_check_gap_does_not_follow_a_0_10_path_out_of_the_receipts_directory`
- `receipt_check_gap_prefers_the_current_file_over_a_0_10_receipt`
- `receipt_check_gap_names_the_file_it_looked_for_and_the_path_route`

The packet, report and LSP controls below cover missing commands and
output paths. The CLI tests check the generated TypeScript command.

- `crates/ripr/src/output/agent_seam_packets_tests.rs::gap_record_packet_rejects_missing_receipt_command`
- `crates/ripr/src/output/first_pr/tests.rs::receipt_path_is_the_out_path_the_printed_receipt_command_writes`
- `crates/ripr/src/lsp/tests.rs::gap_code_actions_suppress_first_repair_packet_without_verify_or_receipt_command`
- `crates/ripr/src/cli/commands/tests.rs::typescript_preview_receipt_command_parses_as_receipt_write`
- `crates/ripr/src/cli/commands/tests.rs::typescript_preview_receipt_command_is_not_ripr_outcome`

## Implementation Mapping

PR 3 (this PR):

- `crates/ripr/src/app/receipt.rs` — `write_receipt()`, `check_receipt()`, `receipt_out_path()`, `ReceiptWriteOptions`, `ReceiptCheckOptions`.
- `crates/ripr/src/cli/commands/receipt.rs` — argv adapter only; delegates to `crate::app::receipt`.

Emitter-alignment (PR 2 — already shipped):

- `crates/ripr/src/output/agent_seam_packets.rs` — `canonical_receipt_command()` used in all seam-packet emitters.
- `crates/ripr/src/output/first_pr.rs` — same.
- `crates/ripr/src/lsp/backend.rs` — same.
- `crates/ripr/src/cli/commands/agent_gap_packet.rs` — same.
- `xtask/src/main.rs` — same.

## CI Proof

- `cargo xtask check-spec-format` passes on this file.
- `cargo xtask check-doc-artifacts` passes with the new registration.
- `cargo xtask check-doc-index` passes with the README entry.
- `cargo xtask check-traceability` passes (tests + code arrays populated in PR 3).
- `cargo xtask check-static-language` passes (no forbidden vocabulary).
- `cargo xtask check-architecture` passes.
- `cargo xtask check-public-api` passes (no new public symbols).
- `cargo xtask check-no-panic-family` passes.
- `cargo xtask check-allow-attributes` passes.
- `cargo xtask check-output-contracts` passes.
- `cargo test -p ripr` — 2480 pass, 1 ignored.

## Metrics

- Gate: acceptance tests 1–7 pass (PR 3 ships `ripr receipt write / check`; PR 2 shipped emitter alignment).
- Status promoted to `accepted` in PR 3 once all gates green.

## Failure Modes

- Missing `--gap` → explicit error, exit non-zero (never silent).
- Invalid `--status` → explicit error listing valid values, exit non-zero.
- Unknown `canonical_gap_id` → explicit error, exit non-zero.
- Malformed receipt on check → explicit error with reason, exit non-zero.
- `ripr outcome` in `receipt_command` slot → test failure (PR 2 enforcement).
