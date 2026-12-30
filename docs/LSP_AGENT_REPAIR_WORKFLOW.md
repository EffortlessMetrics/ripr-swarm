# LSP-First Repair/Receipt Workflow for Agents

This guide documents the end-to-end loop an agent runs via the RIPR LSP/IDE
cockpit to work through one bounded repair attempt: surface a gap, acquire the
bounded packet, make a focused edit, verify, record a receipt, and inspect the
outcome and route quality before deciding to iterate or defer.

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

## Non-Claims (Honesty Bar)

Read this section first. It is not a disclaimer; it is the contract that makes
the loop safe to automate.

- **RIPR does not edit code.** The agent makes every edit. RIPR hands over a
  bounded packet; the edit is the agent's responsibility, not RIPR's.
- **A receipt records the verify evidence that was run; it is not absolute
  semantic proof of correctness.** A receipt whose movement is `improved` means the
  static exposure evidence moved in the expected direction in the bounded region.
  It does not mean the behavior is semantically equivalent or runtime-correct.
- **Limitations are not repair packets.** When RIPR reports a top limitation
  instead of an actionable packet, the limitation describes a gap that cannot be
  safely delegated yet. Do not treat it as a repair; do not run a repair receipt
  command for a limitation.
- **Limited, stale, or incomplete evidence cannot establish improvement.** When
  the receipt outcome is `unknown` or `not_available`, the evidence was
  insufficient to determine movement — that is informative, not a failure to
  report. `not_available` means "not derivable yet", distinct from a real zero
  or a real empty result.
- **Counts must have real producers.** Any count reported as a number must come
  from a real LSP command output or a RIPR artifact. If a count is not directly
  producible, write `not_available` rather than zero. Zero is a real answer;
  `not_available` is honest silence. Never substitute fake-zero for a count that
  was not collected.
- **`not_available` is not the same as zero.** `not_available` means "not
  derivable yet". A count of zero means the producer ran and found nothing.

---

## Overview

```text
Show Status
  -> top packet exists?
     YES -> Copy Top Repair Packet
            -> edit ONLY allowed_edit_surface
            -> run verify_command
            -> run receipt_command
            -> Show Result Record Status
            -> Show Repair Route Summary
            -> outcome improved? -> done for this gap
               outcome unchanged/regressed? -> inspect route-quality guidance; do NOT repeat blindly
     NO  -> inspect top limitation via Show Main Analysis Limit
            -> repair_route describes what would unlock it
            -> do NOT run a repair receipt command for a limitation
```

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

If the status reports a limitation at the top, go to the
[Limitation Path](#limitation-path) section below.

---

## Step 2 — Copy Top Repair Packet (`ripr.collectRepairPacket`)

**VS Code command:** `ripr.copyTopRepairPacket` (`Ctrl+Alt+P`, `Cmd+Alt+P` on
macOS)
**LSP executeCommand:** `ripr.collectRepairPacket`

Only invoke this step when Show Status reported a complete, actionable packet.

The packet shape (defined in [Scoped PR Contract](SCOPED_PR_CONTRACT.md))
carries:

| Field | What it means |
| --- | --- |
| `allowed_edit_surface` | The bounded region the agent is permitted to edit (the edit cage). Edits outside this region violate the packet contract. |
| `verify_command` | The command to run after the edit to capture static exposure evidence. |
| `receipt_command` | The canonical command to record the verify evidence as a receipt. |
| `must_not_change` | Fields the edit must leave unchanged to satisfy the packet contract. |
| `repair_kind` | The category of repair (e.g. `add_boundary_assertion`, `add_exact_error_variant`, or ledger route kinds such as `AddBoundaryAssertion`). Used by route-quality reporting. |
| `source_location` | File and line of the primary anchor, or `source_location_unresolved`. |
| `confidence` | The packet's `confidence_basis`, such as `static_only` or `fixture_backed`; `static_only` when the packet names none. Either way it is static evidence, not a runtime result. |

If the packet field is absent or the status reported `not_available`, the packet
is not ready. Do not fabricate a packet or attempt an edit without one.

The command takes no arguments for the top packet, or one object
`{"gap_id": "..."}` for a specific gap; any other first argument is a `-32602`
InvalidParams error. A `gap_id` that is present but not a string (for
example `42`, `true` or an array) is also an InvalidParams error naming
`gap_id`; it never falls back to the top packet. An absent, `null`, empty or
blank `gap_id` asks for the top packet. When neither `target/ripr/reports/actionable-gaps.json` nor
`target/ripr/reports/gap-decision-ledger.json` holds a packet, the result is a
`not_actionable_or_incomplete` packet whose `reason` names both files, says
that `ripr check` writes neither (rerunning this command after it still finds
no packet), and names the CLI route for the current change instead: `ripr check --root <workspace>` to list its
gaps, then the repair start `check` prints for one (`ripr repair <id> --root <workspace>` for Rust;
Python and TypeScript gaps use the gap-bound start `check` prints). `<workspace>` is the server's workspace root,
shell-quoted, so the commands work from any terminal; a root the editor cannot copy is not printed, and the reason
says to run the commands from the workspace root instead. The result is `null` only when the server
cannot read its own workspace-root state after an internal failure; restart
the language server if that happens.

---

## Step 3 — Edit Only the `allowed_edit_surface`

Make the narrowest focused edit that addresses the gap named in the packet.

Rules:
- Edit **only** files and symbols within `allowed_edit_surface`. Edits outside
  that surface violate the edit cage and invalidate the receipt.
- Do not change behavior named in `must_not_change`.
- Do not add production logic; the gap is a test-coverage gap, not a missing
  production feature.
- Do not run a receipt command before the edit is complete.

If the edit surface is ambiguous or the packet seems to describe a production
gap rather than a test gap, stop and re-read the limitation path. A packet that
requires a production change is not an actionable test-coverage packet.

---

## Step 4 — Run the `verify_command`

Run the `verify_command` from the packet exactly as provided.

When it is a static comparison (`ripr agent verify`), it compares a before and
an after snapshot and captures neither. Write the after snapshot first (see
[Working order from a saved change](#working-order-from-a-saved-change)). Do
not modify the command or substitute a different comparison; the packet's verify
command is the canonical measure for this gap.

If the verify command fails (non-zero exit), check whether the edit, the setup
or a missing input caused it. Do not record a successful run.

---

## Step 5 — Run the `receipt_command`

Run the `receipt_command` from the packet to record the verify evidence.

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

The receipt status panel reports:

- The `receipt_status`: `improved`, `unchanged`, or `not_available` for the
  current gap's receipt movement state.
- The `latest_attempt_outcome`: `evidence_improved`, `unchanged`, `regressed`,
  `unknown`, or `not_available`.
- The `missing_receipt_reason`: why receipt movement is unavailable when it
  cannot be derived.

If `receipt_status` is `improved`
and `latest_attempt_outcome` is `evidence_improved`,
the current receipt evidence reports movement in the expected direction. The
packet loop is complete for this gap.

If `latest_attempt_outcome` is `unchanged`, `regressed`, or `unknown`, do not
repeat the edit blindly. Proceed to step 7.

---

## Step 7 — Show Repair Route Summary (VS Code command)

**VS Code command:** `ripr.showRouteQuality`
**Backing LSP executeCommand:** `ripr.collectReceiptStatus`

Run when the receipt outcome is `unchanged`, `regressed`, or `unknown`, or any
time you want to understand whether this `repair_kind` tends to move evidence.

Route quality reports:

- The report `status` and up to three `top_repair_kind_rows` entries, including
  each row's `repair_kind`, `attempted`, and `success_rate` when available.
- Whether this `repair_kind` has a track record of moving exposure evidence in
  the `improved` direction.
- Whether the gap structure (exposure class, propagation path, oracle strength)
  suggests that a test edit is the right repair route at all.
- Advisory guidance on what a more effective next step might be (e.g. a
  different `repair_kind`, a production fix first, or a limitation acknowledgment).

If route quality reports that this repair kind rarely moves evidence for this
exposure class, do not iterate. Record the outcome as `unknown` or `unchanged`,
read the guidance, and consider whether the gap should be escalated to a named
limitation.

---

## Limitation Path

When Show Status reports a limitation at the top instead of an actionable
packet, the loop takes a different branch:

**Command palette:** `ripr: Show Main Analysis Limit`
**LSP executeCommand:** `ripr.collectTopLimitation`

The limitation panel reports:

- The named gap that blocks delegation.
- The `repair_route`: what must happen before an actionable packet can be
  produced. Common routes include: production behavior needs a test-facing
  discriminator, exposure class is `no_static_path` (no reachable probe), or
  evidence is `infection_unknown` (analysis could not determine propagation).
- Whether the route is something the agent can address (e.g. by adding a
  specific integration test), or whether it requires a human decision (e.g. a
  design change that would make the behavior observable).

**Do not treat a limitation as a repair packet.** There is no `allowed_edit_surface`
for a limitation because the repair is not bounded. Do not run a repair receipt
command for a limitation; such a receipt would record an unbounded edit as
evidence, which violates the honesty bar.

Instead: read the `repair_route`, record it in the relevant issue or PR body,
and either address the prerequisite condition or defer the gap with a named
explanation.

---

## Supporting Commands

| VS Code title | LSP or VS Code command | When to use |
| --- | --- | --- |
| `ripr: Show Status` | `ripr.collectWorkspaceStatus` | Start of every loop iteration |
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
| `receipt_status: improved`, `latest_attempt_outcome: evidence_improved` | Gap is validated by receipt evidence for this attempt. Record and move to the next gap. |
| Route quality advises against this repair kind | Record the outcome, read the guidance, escalate or defer. |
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
