# RIPR-SPEC-0458: Rust Gap IDs in `agent repair --gap-id`

Status: accepted

Owner: product / cli

Created: 2026-11-29

Linked issues:

- [#16327](https://github.com/EffortlessMetrics/ripr-swarm/issues/16327) -
  `ripr check` prints a Rust producer gap id as the script-facing gap id,
  while `agent repair --gap-id` refuses that same id.

## Problem

`ripr check` labels the canonical Rust producer gap id `Gap ID (for
scripts)`, but `agent repair --gap-id` admitted only the TypeScript and
Python diff-scoped gap-bound subjects. A script that pasted the printed Rust
id therefore exited at argument validation even though the same id already
named one seam through the canonical-id resolver used by `ripr repair` and
`agent repair --seam-id`.

## Behavior

1. `agent repair --gap-id` accepts a non-empty canonical Rust producer gap id
   beginning `gap:rust:` exactly as `ripr check` prints it. The id is
   normalized to the existing canonical-gap seam repair route: the shared
   resolver maps it to exactly one repair-eligible seam or keeps the existing
   unknown, ambiguous and ineligible refusals. No Rust finding enters the
   TypeScript/Python check-findings snapshot loop.
2. `--base` is optional for a Rust gap id. When present it is retained as
   the comparison the seam admission check reads, and an unresolvable base
   refuses before an attempt is written. TypeScript and Python gap ids still
   require `--base` and keep their RIPR-SPEC-0311 gap-bound before/after
   semantics.
3. `--gap-id` remains exclusive with `--seam-id` and belongs only to the
   before phase. Unknown or malformed non-Rust prefixes keep their usage
   refusal; a well-formed but stale or ambiguous Rust id fails through the
   shared resolver, not argument validation.

## Required Evidence

- An installed Rust fixture: the exact `gap:rust:` value printed as
  `Gap ID (for scripts)` is accepted by `agent repair --gap-id` without
  `--base` and reaches the existing before-phase seam repair output.
- Parser evidence: a Rust id is normalized into the seam route with and
  without `--base`; TypeScript and Python canonical ids still require
  `--base`, and malformed or unsupported gap prefixes are refused.
- The existing TypeScript/Python installed journeys are unchanged negative
  controls for the diff-scoped gap-bound flow.

## Non-Goals

- A Rust check-findings snapshot or gap-closure receipt protocol; Rust keeps
  its seam repair transaction and verification flow.
- Runtime execution or runtime sufficiency claims.

## Acceptance Examples

1. `ripr check` prints
   `Gap ID (for scripts): gap:rust:src/lib.rs:shipping:predicate_boundary:predicate:weight==25`;
   `ripr agent repair --gap-id <that id> --phase before` starts the before
   phase rather than exiting at argument validation.
2. The same Rust command with the printed comparison's `--base` is accepted,
   while `ripr agent repair --gap-id <typescript-or-python-id> --phase before`
   without `--base` is refused as before.
3. A Rust-shaped id that names no current seam follows the ordinary unknown
   or stale seam refusal path.

## Test Mapping

- `crates/ripr/tests/check_repair_agree.rs::rust_gap_id_printed_by_check_is_accepted_by_agent_repair_gap_id`
- `crates/ripr/tests/check_repair_agree.rs::rust_gap_id_repair_with_an_unresolvable_base_refuses_before_starting`
- `crates/ripr/src/cli/agent/tests.rs::agent_repair_rust_gap_id_parses_as_the_seam_repair_route`
- `crates/ripr/src/cli/agent/tests.rs::agent_repair_gap_id_is_exclusive_and_typescript_or_python_only`

## Implementation Mapping

- `crates/ripr/src/cli/agent.rs`: the `--gap-id` parser normalizes only a
  Rust producer gap id into the existing seam id slot before before-phase
  translation.
- `crates/ripr/src/cli/mod.rs` and
  `crates/ripr/src/cli/commands/agent.rs`: the existing canonical-id seam
  translation and repair-admission owner resolve the normalized id.
- `docs/CLI_REFERENCE.md`: the public flag contract.

## Metrics

- `unit_test_pass_rate`: the tests above are required Rust tests.
