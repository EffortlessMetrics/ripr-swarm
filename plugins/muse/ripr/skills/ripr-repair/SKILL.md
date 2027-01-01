---
name: ripr-repair
description: Read RIPR static exposure evidence once as places to look, then break each changed behavior and add a test only where no test notices the break; a repair-ready gap can also get a durable repair attempt. Use when a user asks whether tests are strong enough for a change or to fix what they miss.
---

# RIPR repair

RIPR answers one question: for the behavior changed in this diff, do the
current tests appear to contain a discriminator that would notice if
that behavior were wrong? It is static evidence only. Never describe a RIPR result as `killed`, `survived`, `untested`, `proven`, or `adequate`, <!-- ripr-allow: static-language: names the prohibited terms to forbid them -->
and never promote a static class (`exposed`, `weakly_exposed`,
`reachable_unrevealed`, `no_static_path`, `infection_unknown`,
`propagation_unknown`, `static_unknown`) into a runtime outcome.

## Ownership

| Component | Owns |
| --- | --- |
| Muse | Reasoning, choosing the action, editing code, running authorized tests |
| RIPR MCP | Read-only analysis, findings, limitations, readiness, evidence |
| RIPR CLI | Durable repair-attempt preparation and static after-phase recording |
| This skill | Discovery, workflow guidance, bounded orchestration, failure handling |

RIPR's list is a set of places to look, not a result: an empty list does
not show the tests are enough, a listed item may already be covered, and
the breaks in step 6, not a second analysis, decide what to write.

The MCP server never edits, runs tests, or executes verification.
`ripr_prepare_repair` is an in-memory readiness transaction; it does not
replace the durable CLI attempt below and authorizes nothing.

Prerequisite: an MCP-capable `ripr` binary on PATH (current 0.11+;
released 0.10.0 has no `mcp` command). If no `ripr_*` tools are live,
run the `ripr-setup` workflow and stop with its outcome.

## Workflow

Analyze once (steps 1-2), then break and test (steps 5-6). Steps 3, 4
and 7 are the guided route, used only when an item is repair-ready. On
ordinary changes usually none is; that is not a stop.

1. Establish scope and analyze once. Call `ripr_workspace_status`
   without arguments and confirm the session's startup-bound root; use
   `ripr-setup` if unsure. Call `ripr_refresh` with `source` explicit:
   `"worktree"` for relevant saved tracked edits, or `"committed"` for
   an intentionally committed diff, and pass any explicitly selected
   `base`; neither option is sticky. Record the requested scope, the
   returned source/base where disclosed, snapshot id, and
   `fresh_for_working_tree`. Bind subsequent evidence reads to that
   snapshot. A failed refresh's last-known-good snapshot is not new
   evidence, and excluded edits are not analyzed. An empty scope is not
   an all-clear: surface `empty_scope_hint` when present, or
   `worktree_base_hint` when a worktree refresh checked no behavior
   (usually only tests changed after the base) and follow its retry.
   Retry only a refresh that failed or analyzed the wrong scope.
2. Read the list once. Page `ripr_list_gaps` without a `repair_ready`
   filter and record each item's `canonical_id`, class, file, and line.
   From the diff and those items, list what the change is meant to do:
   each new branch, boundary, early exit, removed guard, error, and
   return value. Read one item with `ripr_get_gap` only when its changed
   behavior, missing discriminator, or the sink an oracle must observe
   is unclear from the summary. Reach plus a strong oracle is not
   `exposed` unless the oracle observes the changed sink; a test that
   only checks a neighboring value is the incorrect-repair control, not
   a repair. With no item, a typed limit, or a failed analysis, say so
   and continue at step 5 from the diff alone.
3. Guided route, optional: only for an item whose summary reports
   `repair_packet_ready: true`. `ripr_get_top_limitation` and
   `ripr_get_repair_card` must refer to the selected item and snapshot.
   Require the gap's `readiness.repair_packet_ready` and the card's
   `readiness.repair_ready` to be true. Otherwise, or when a limitation
   blocks the seam, record the exact typed stop, prepare no attempt, and
   continue at step 5 by hand. Never invent a test target or upgrade
   readiness. A wrong actionable signal is worse than a missed advisory
   one.
4. Guided route: prepare a durable attempt with the CLI before any test
   edit, using the repair card's `card.subject.seam_id`. Keep this seam
   ID distinct from the canonical gap ID:

   ```text
   ripr agent repair --root . --seam-id <seam-id> --phase before --json
   ```

   Run in the same established repository root and check that the
   returned packet describes the selected subject. Preserve the returned
   repair-attempt ID, expected test file, allowed edit scope, manifest
   path, and exact next command. The default manifest is
   `target/ripr/repair-attempts/<repair-attempt-id>/attempt.json`; use the
   returned location rather than guessing a path or substituting an
   in-memory MCP transaction ID. Stop the guided route before editing if
   preparation refuses or reports `baseline_ambiguous: true`. Rust
   preparation requires an effective ignore rule for all of `target/`;
   report a missing rule for authorized resolution before preparation,
   not a silent configuration change during the attempt. Never invent an
   attempt, snapshot, or receipt ID, or rewrite retained before evidence.
5. Break each listed behavior, under the user's execution authority.
   Use an isolated disposable copy/worktree reproducing the relevant
   current source and test bytes, including saved edits. Never mutate
   the user's production files or index for a break. Make one small
   plausible mistake at a time in the changed code (shift a boundary,
   drop a condition, a call or an early exit, swap a value, or restore
   the pre-change behavior), run the nearest tests (`cargo test` for
   Rust), and undo it before the next one. Record the exact test
   selection, command, exit status, and a nonempty test result.
   Execution is never an MCP capability. A test that fails at an
   assertion on the broken behavior already notices it: write nothing
   for that break. An unrelated suite failure, compile failure, or zero
   selected tests is not that result. If a safe authorized copy is
   unavailable, record the missing evidence rather than forcing an
   unsupported route or inventing a completed repair.
6. Write a test only for a break no test notices, when the behavior
   really changed. Make one focused test edit under normal
   authorization, next to the related test: assert the exact changed
   behavior at its boundary (the value, error, or ordering the diff
   alters), with expected values worked out from what the change is
   meant to do, not copied from a run. Do not expand into unrelated
   production changes, and do not re-bless expectations you have not
   independently derived from the contract. Preserve pre-existing
   changes and, in a guided attempt, stay within the returned allowed
   edit surface. Require the exact new or strengthened test to pass on
   the real code and fail at the intended assertion on the break. A test
   that passes under both behaviors does not discriminate; iterate or
   report that result. Restore the copy's captured correct bytes, check
   byte-for-byte restoration, rerun the same test, and confirm the
   control left the original worktree and index unchanged. Keep control
   files and captured output outside the repair root. If the real code
   returns a value the change does not intend, or another test fails,
   stop and report it; do not pin it. A wholly untracked new test file
   is excluded from a guided attempt's worktree analysis. If that path
   and its Git-index change are authorized, include only it with
   `git add -N -- <new-test-path>`; preserve the existing index and report
   the action. Never stage all files or widen the retained edit scope to
   make an attempt pass.
7. Guided route: finish using the exact next command returned by
   preparation, with the same repair-attempt ID and any returned store
   argument. Its ordinary form is
   `ripr agent repair --root . --attempt <repair-attempt-id> --phase after`.
   Read the actual receipt state and limitations; a successful static
   after phase is not executed-test evidence. Preserve the CLI's shared
   admission rules: ordinary focused-test descendant commits are
   supported, while trust-bound Python attempts keep their exact-HEAD
   and authority requirements. The `verify` phase remains separately
   authorized and trust-bound; run only its supported route with the
   user's explicit verification authorization and operator identity.
8. Finish. The work is done when each behavior on the step 2 list has a
   break that a test notices or a stated reason why none can, and the
   relevant tests pass on the real code. Do not refresh again to clear
   the list: a listed item can stay listed after a discriminating test
   exists, and an unchanged class does not undo an executed result. A
   guided attempt's after phase is its static record. Refresh again
   only when the user asks for a new analysis; then pass `source` and
   the step 1 `base` explicitly, check the returned source/scope and
   `fresh_for_working_tree`, and compare the same `canonical_id` without
   substituting a different item.
9. Report compactly: the listed items and what the change is meant to
   do; each break with the test that notices it, or the reason none
   can; the tests added, with original-behavior and broken-behavior
   results; for a guided attempt, the after-phase class movement and
   receipt/attempt identity; snapshot ID; limitations, including that
   static evidence does not establish runtime detection and these
   observations do not establish general test-suite sufficiency.

## Token discipline

Summaries before evidence: one `ripr_list_gaps` page, one `ripr_get_gap`
at a time, quote classes and IDs rather than whole evidence documents.
Follow `continuation.next_page` instead of widening limits past the
refused bound (a larger `limit` is refused, not clamped). One refresh
per task; do not refresh to clear the list.

## Refusals

Typed failures (`stale_snapshot`, `item_not_found`, `no_snapshot`,
`attempt_not_found`, `result_too_large`, `invalid_argument`,
`repair_not_ready`, base-trust stop reasons) are answers. Follow the
`recovery` route the failure names, or report it. A refused card or
preparation ends the guided route only; the break-and-test steps go on
by hand. If a step fails mid-attempt, preserve the attempt and explain the exact refusal;
do not invent a green completion. A better static class without a
discriminating executed test is not a completed repair.
