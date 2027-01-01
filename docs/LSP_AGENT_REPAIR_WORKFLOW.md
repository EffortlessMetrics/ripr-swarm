# LSP-First Repair/Receipt Workflow for Agents

Use the language server to inspect one gap, copy the instructions for a
focused test change and review the result. The client displays evidence
from the saved workspace. You or your agent make the edit and run the
commands you have reviewed.

The companion human-facing tutorial is
[Editor First Run To First Receipt](EDITOR_FIRST_RUN_TO_FIRST_RECEIPT.md).
That guide walks the one-time install-and-diagnose path. This guide assumes a
working RIPR setup and describes the programmatic agent loop.
In a repository that has no packet yet, or for a before snapshot, start with
[Working order from a saved change](#working-order-from-a-saved-change).

See [Agent Operating Model](AGENT_OPERATING_MODEL.md) for orchestration
economics, the scoped-PR contract, and why constraints enable autonomy. See
[Scoped PR Contract](SCOPED_PR_CONTRACT.md) for the edit-cage, verify, receipt,
and must_not_change shape a repair packet carries. See [Learnings](LEARNINGS.md)
(`2026-06-11` entries) for the evidence-to-repair isomorphism and the honesty
bar that governs all RIPR output.

---

## What the evidence means

- A current packet identifies a gap, the allowed test edits and the checks
  to run. If you see a limitation instead, follow its recovery steps.
- Record test execution separately from a change in static evidence. An
  `improved` movement describes the comparison for this gap at that point
  in time. It cannot establish runtime correctness.
- Preserve `unknown` and `not_available` when the comparison is incomplete,
  stale or unavailable. Only report a count of zero when the producer
  actually counted zero.

---

## Overview

1. Save your changes, check status and refresh stale evidence.
2. Inspect the complete packet for one gap. If no packet is available,
   follow the [limitation path](#limitation-path).
3. Edit only the permitted tests, verify the change and record the result.
4. Match the recorded outcome to that gap and attempt before deciding
   whether to try another edit.

---

## Step 1 — Show Status (`ripr.collectWorkspaceStatus`)

In VS Code, the Command Palette lists `ripr: Show Status`,
`ripr: Refresh Full Analysis` and `ripr: Show Main Analysis Limit`. The other
commands named in the steps below are hidden from it: assign a key to the
command ID in Keyboard Shortcuts, or call the LSP command from your client.

**Command palette:** `ripr: Show Status`
**LSP executeCommand:** `ripr.collectWorkspaceStatus`

Run this first. The status panel reports:

- The current workspace run status (`run_status`): whether evidence is fresh,
  stale, or incomplete.
- The top actionable packet summary, if one is available: its canonical gap ID,
  file and commands. Read the repair kind from the full packet; the summary's
  `repair_kind` currently reads `actionable`.
- The top limitation, if no actionable packet is available: a named gap with a
  `repair_route` that describes what is required to unlock delegation.

Do not proceed to copy a packet if the status is stale or incomplete. Save your
files, run `ripr: Refresh Full Analysis` (`ripr.refresh` over LSP), then re-run
Show Status. A CLI `ripr check` does not update the running server.
If you built a gap ledger and then edited a test, a refresh alone can leave the
status `stale`: the ledger is older than your files. Rebuild it as described
under [Working order from a saved change](#working-order-from-a-saved-change).

If there is no actionable packet, read the [limitation path](#limitation-path).

---

## Step 2 — Copy Top Repair Packet (`ripr.collectRepairPacket`)

**VS Code command:** `ripr.copyTopRepairPacket` (`Ctrl+Alt+P`, `Cmd+Alt+P` on
macOS)
**LSP executeCommand:** `ripr.collectRepairPacket`

Only invoke this step when Show Status reported a complete, actionable packet.

Check the returned fields against the [Scoped PR Contract](SCOPED_PR_CONTRACT.md).

| Field | What it means |
| --- | --- |
| `allowed_edit_surface` | The bounded region the agent is permitted to edit (the edit cage). Edits outside this region violate the packet contract. |
| `verify_command` | The check for the edit. This may run a project test or compare static evidence. |
| `receipt_command` | The command that records the result for this gap. Check its required inputs before running it. |
| `must_not_change` | Fields the edit must leave unchanged to satisfy the packet contract. |
| `repair_kind` | The category of repair (e.g. `add_boundary_assertion`, `add_exact_error_variant`, or ledger route kinds such as `AddBoundaryAssertion`). Used by route-quality reporting. |
| `source_location` | File and line of the primary anchor, or `source_location_unresolved`. |
| `confidence` | The packet's `confidence_basis`, such as `static_only` or `fixture_backed`; `static_only` when the packet names none. Either way it is static evidence, not a runtime result. |

Stop if the reply is missing, carries `status: "not_actionable_or_incomplete"`
or lacks the target, allowed edit surface or commands. Check the `reason`
and `recovery` fields when present. A reply with `kind: "repair_packet"`
can still be a refusal.

For `ripr.collectRepairPacket`, pass `arguments: []` for the top packet or
`arguments: [{"gap_id": "..."}]` for a specific gap. A null first argument
also selects the top packet. Other non-object first arguments return
`-32602` (InvalidParams), as does a non-null `gap_id` of the wrong type.
An absent, null, empty or blank `gap_id` selects the top packet.

The server looks in `target/ripr/reports/actionable-gaps.json`, then in
`target/ripr/reports/gap-decision-ledger.json`. If neither supplies a
packet, the response explains why. Running `ripr check` writes neither file.
To work on the current change through the CLI, run the
`ripr check --root <workspace>` command the response names and follow the
repair command it prints, if any. `<workspace>` is the server's workspace
root, shell-quoted so the command works from any terminal. When that root
cannot be copied safely, the response says to run from the workspace root
instead.

---

## Step 3 — Edit Only the `allowed_edit_surface`

Check that `canonical_gap_id` and the source location match the change you
intend to address. Edit only the test files and symbols the packet allows,
respect `must_not_change` and save the edit. If the scope is unclear or the
change would require a production edit, stop and inspect the evidence again.

---

## Step 4 — Run the `verify_command`

Review the command, working directory and selected test or comparison before
running it. For example, a packet can name a focused `cargo test` command.
Record its exit status and which tests actually ran. A command that compares
static before/after artifacts instead reports how the analysis changed.
Keep those observations separate.

When it is a static comparison (`ripr agent verify`), it compares a before and
an after snapshot and captures neither. Write the after snapshot first (see
[Working order from a saved change](#working-order-from-a-saved-change)). Do
not modify the command or substitute a different comparison; the packet's verify
command is the canonical measure for this gap.

If the verify command fails (non-zero exit), check whether the edit, the setup
or a missing input caused it. Do not record a successful run.

---

## Step 5 — Run the `receipt_command`

Inspect the supplied command and check that its inputs belong to this
attempt. Run it only when the required inputs are present. The command
determines what you can learn from the resulting record.

The two receipt commands record different things:

- `ripr receipt write`, which a gap-ledger packet supplies, records
  `verify_status` (`passed`, `failed`, `not_run` or `unknown`) as you pass it.
  The supplied command ends in `--status not_run`; set the real outcome.
- `ripr agent receipt` records the static movement in `provenance.movement`
  (`improved`, `changed`, `regressed`, `unchanged`, `new` or `resolved`).

A movement of `improved` means the static exposure evidence moved in the
expected direction. It does not mean the behavior is semantically verified or
runtime-correct.
Until the gap ledger is rebuilt it holds no movement for a new receipt, and
`receipt_status` instead repeats the verify status that `ripr receipt write`
recorded: `verify_passed`, `verify_failed`, `verify_not_run` or
`verify_unknown`. That is the outcome you gave the receipt, not a movement.

A receipt outcome of `unknown` or `not_available` means the evidence was
insufficient to determine movement. Do not re-run the receipt to force a
different outcome; inspect the route-quality guidance in step 7 instead.

---

## Step 6 — Show Result Record Status (`ripr.collectReceiptStatus`)

**VS Code command:** `ripr.showReceiptStatus`
**LSP executeCommand:** `ripr.collectReceiptStatus`

Run after the receipt command completes. This reads the gap ledger and the
attempt ledger, not the receipt files above, so it can report `not_available`
after a receipt was written (a current limitation).

Check the three fields separately.

- `receipt_status` reports the matching gap's recorded movement from
  `gap-decision-ledger.json`, such as `improved` or `unchanged`.
- `latest_attempt_outcome` comes from `swarm-attempt-ledger.json`.
  Without a selected gap, it can describe the first entry in that file.
- `missing_receipt_reason` can say `no_attempt_recorded` when an actionable
  record has a receipt command but no movement.

These fields can each be `not_available`. Writing a receipt alone does not
populate the two ledgers.

Check the gap ID and attempt in the underlying records before attributing
either result to the edit. If they match and show `improved` and
`evidence_improved`, record that movement. For an unchanged, regressed or
unknown outcome, inspect the route summary before editing again.

---

## Step 7 — Show Repair Route Summary (VS Code command)

**VS Code command:** `ripr.showRouteQuality`
**Backing LSP executeCommand:** `ripr.collectReceiptStatus`

Run when the receipt outcome is `unchanged`, `regressed`, or `unknown`, or any
time you want to understand whether this `repair_kind` tends to move evidence.

Read `route_quality_summary`. It gives the report status and up to three
`top_repair_kind_rows`, each with a repair kind, attempt count and success
rate when available. A missing, empty or blocked report returns
`not_available`. Compare the rows with the selected gap's evidence before
choosing another edit. The summary cannot tell you why this attempt failed.

---

## Limitation Path

When Show Status reports a limitation without an actionable packet,
inspect the main analysis limit.

**VS Code command:** `ripr.showTopLimitation`

**LSP executeCommand:** `ripr.collectTopLimitation`

Read `limitation_category` and `why_not_actionable` to identify what
blocked the packet. `recovery_route` (also returned as `repair_route`)
names the next action, such as a refresh or selecting a single root and
restarting. Check the reported scope and completeness before retrying.

A limitation grants no edit scope. Record what blocked the repair, then
address the prerequisite or defer the gap. Skip the receipt command.

---

## Supporting Commands

| VS Code title | LSP or VS Code command | When to use |
| --- | --- | --- |
| `ripr: Show Status` | `ripr.collectWorkspaceStatus` | Start of every loop iteration |
| `ripr: Refresh Full Analysis` | `ripr.refresh` | Refresh the saved workspace before checking status again |
| `ripr: Copy Top Repair Packet` | `ripr.collectRepairPacket` | When an actionable packet is available |
| `ripr: Copy Verify Command (Top Repair Packet)` | `ripr.copyTopVerifyCommand` | Copy the verify command to the clipboard |
| `ripr: Copy Result Record Command (Top Repair Packet)` | `ripr.copyTopReceiptCommand` | Copy the top packet's receipt command to the clipboard |
| `ripr: Copy Result Record Command (Result Record Status)` | `ripr.copyReceiptCommand` | Copy the current gap's receipt command to the clipboard |
| `ripr: Show Result Record Status` | `ripr.collectReceiptStatus` | After the receipt command completes |
| `ripr: Show Repair Route Summary` | `ripr.showRouteQuality` | When outcome is unchanged, regressed, or unknown |
| `ripr: Show Main Analysis Limit` | `ripr.collectTopLimitation` | When no actionable packet is available |
| `ripr: Open Repair Attempt History` | `ripr.openAttemptLedger` | Inspect the full attempt history for this gap |
| `ripr: Open Report` | `ripr.openReport` | Open the full RIPR report for this workspace |

---

## Loop Termination Conditions

Stop iterating when one of the following is true:

| Condition | Action |
| --- | --- |
| `receipt_status: improved`, `latest_attempt_outcome: evidence_improved` | Confirm both records refer to this gap and attempt, then record the static movement. |
| The route summary shows little improvement for this repair kind | Review the underlying attempts and decide whether another edit is warranted. |
| Two consecutive `unchanged` or `regressed` outcomes | Do not iterate a third time without re-reading route quality and the packet. |
| Status reports stale or incomplete evidence | Save, run `ripr: Refresh Full Analysis` (`ripr.refresh`), then re-evaluate. A gap ledger older than your files must also be rebuilt (see Step 1). |
| Limitation at top with no actionable packet | Follow the [Limitation Path](#limitation-path); do not attempt a bounded edit. |

A receipt with movement `improved` states that evidence moved; it does not close
the gap forever. Future diffs can re-expose the same behavior. The receipt is a
point-in-time record, not a permanent guarantee.

---

## Working order from a saved change

The server reads packet files; it does not create them. In a Rust repository
there are two ways forward: a CLI repair attempt, which replaces the steps above
(the server's packet and receipt-status commands do not read its files), or a
gap ledger, which gives the server a packet for step 2.

**Repair attempt.** Commit the production change on your branch. Start with the
`ripr agent repair ... --phase before` command that `ripr pilot`, the
`full`-profile hover or the `Start repair: copy repair command` action gives.
Add the focused test and run it yourself, then run the
`ripr continue --root <root> --attempt <id>` command the first step printed. It
writes the after snapshot, verify result and receipt under `target/ripr/`,
reports the static movement, and does not run your test.

**LSP packet.** If `ripr.collectRepairPacket` returns no packet, build the gap
ledger before editing the test:

```bash
mkdir -p target/ripr/pilot
ripr check --root . --format repo-exposure-json > target/ripr/pilot/repo-exposure.json
ripr reports gap-ledger --repo-exposure target/ripr/pilot/repo-exposure.json
```

The first file is also the before snapshot that the packet's `verify_command`
reads. After editing the test, write the after snapshot, then run that command:

```bash
ripr check --root . --format repo-exposure-json > target/ripr/pilot/after.repo-exposure.json
```

Pass the same `--base` to both snapshots, or to neither.

Keep the packet you collected before the edit. To clear a `stale` status after
the edit, rebuild the ledger from the after snapshot, which leaves the before
snapshot in place, then run `ripr.refresh`:

```bash
ripr reports gap-ledger --repo-exposure target/ripr/pilot/after.repo-exposure.json
```

A rebuilt ledger no longer holds a packet for a gap that the edit closed. The
kept packet's `receipt_command` ends in `--status not_run`: replace that with
`passed` or `failed` for the command named in `--verify-command`.
`ripr receipt write` saves its record under `target/ripr/receipts/`, which
`ripr.collectReceiptStatus` does not read, so that reply can stay
`not_available` afterward (a current limitation). Read static movement from the
verify output.

---

## Connection to Other Docs

- [Scoped PR Contract](SCOPED_PR_CONTRACT.md) — defines the packet shape:
  edit-cage, verify, receipt, must_not_change.
- [Agent Operating Model](AGENT_OPERATING_MODEL.md) — orchestration economics,
  verify-don't-trust discipline, and why constraints enable autonomy.
- [Editor First Run To First Receipt](EDITOR_FIRST_RUN_TO_FIRST_RECEIPT.md) —
  the human-facing install-to-receipt tutorial for VS Code; cross-links here for
  the programmatic agent continuation.
- [Learnings](LEARNINGS.md) (`2026-06-11: The Evidence-to-Repair Campaign`) —
  the product/process isomorphism lesson: the builder and the built share an
  architecture; the repair loop IS the operating model, externalised.
- [Static Exposure Model](STATIC_EXPOSURE_MODEL.md) — the RIPR chain and
  exposure vocabulary: `exposed`, `weakly_exposed`, `reachable_unrevealed`,
  `no_static_path`, `infection_unknown`, `propagation_unknown`, `static_unknown`.
- [Output Schema](OUTPUT_SCHEMA.md) — the versioned JSON shape that backs every
  packet, receipt, and limitation field referenced in this guide.
