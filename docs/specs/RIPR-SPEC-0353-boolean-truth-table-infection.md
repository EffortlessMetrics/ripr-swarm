# RIPR-SPEC-0353: A pure bool `&&`/`||` owner is infected when its directly-called literal rows tell the changed chain from each one-step mutation

Status: proposed

Owner: product / analysis

Created: 2026-10-25

Linked proposal:

- None yet

Linked ADRs:

- None yet

Linked plan:

- None yet

Linked issues:

- #6488
- #9619
- #10386

Linked PRs:

- None yet

Support-tier impact:

- No tier change. Rust static analysis stays advisory; this only stops one
  fully-read call shape from reading `infection_unknown`.
- Claim boundaries remain governed by
  [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- Register this spec in `.ripr/traceability.toml`.
- No output schema change.

## Problem

`can_ship(paid, in_stock)` is `paid && in_stock`. An edit that reorders its
operands has no literal boundary, so the infection stage reads
`infection_unknown` ("no literal boundary was visible") even when the tests
call `can_ship(true, true)`, `can_ship(true, false)` and `can_ship(false,
true)`. For a bool chain the boundary is the truth table, and these calls
already pin it: the `||` swap, the constant `true`, the constant `false` and
a negated operand each disagree with the chain on one of those rows.

## Behavior

The infection stage reads `yes` for a changed predicate that has no literal
boundary when every item holds:

1. The owner's whole body is the changed chain: one `&&` chain or one `||`
   chain (never both) whose operands are bool parameters, each after any
   number of `!`. A comparison operand, call, field, cast, parenthesis or
   rebinding statement declines (the `ShortCircuitTail` grammar of
   RIPR-SPEC-0197 rule 3).
2. The edit keeps the connective sequence (`same_connectives`); an added,
   removed or re-connected operand declines.
3. No function other than the related tests calls the owner by name.
4. Every related test reaches the owner only by direct calls with plain
   boolean or decimal literal arguments, one owner call per line, with no
   builder, helper or user macro that could feed other inputs. The one
   table form read is the constant table loop below.
   Each such test is a plain `#[test]` (no `#[ignore]`, `#[should_panic]` or
   other attribute) whose body is only top-level `assert!([!]owner(..));` or
   `assert_eq!`/`assert_ne!` of an owner call against `true`/`false`: a row
   under a branch, a closure, a binding, a message or a tautology such as
   `r == r` or `|| true` is not a row.
5. Every owner call's arguments are readable, and across the calls some row
   gives a different value for the chain than each of: the other connective,
   the constant `true`, the constant `false`, and the chain with any single
   operand negated.

6. For the `return_value` probe on that same chain, the owner's tail is the
   returned value even though a digit-free chain carries no value marker.
   The probe then gets a `ReturnValue` sink and the direct-return witness may
   complete, so a strong exact oracle on the call reads `exposed`. Without
   rules 1 to 5 the sink stays unknown and propagation is unchanged.

Constant table loop. A related test may instead be a plain `#[test]` that
holds only a table of bool-literal tuples and one loop over it,

```rust
let rows = [(true, true, true), (true, false, false), (false, true, false)];
for (paid, in_stock, want) in rows {
    assert_eq!(can_ship(paid, in_stock), want);
}
```

where every owner argument is a loop variable or a bool literal, the expected
value is a loop variable, every cell read is a bool literal, and the loop body
is exactly one `assert_eq!` of the owner call with an optional plain string
message (a message with format arguments, a
`continue`, an `if`, a computed or short row, a rebound name or a second
statement declines). Each tuple is one run, in the owner's parameter order,
and joins the direct-call runs under rule 5. A property loop over inputs
(`for paid in [true, false]`) is not a table and keeps its reading.

Assertion macros are trusted by name for every row, direct or table. When any
indexed file defines, imports or may glob in a macro under `assert`,
`assert_eq` or `assert_ne`, the owner counts as having other callers (the same
refusal as rule 3), because the rows may never be compared (#10386). A no-op
`macro_rules! assert_eq` ahead of the tests keeps `infection_unknown`.

Conditions the code adds to rule 3: a bare-name mention of the owner in any
non-test function, or in a `macro_rules!` body, counts as another caller (the
`macro_rules!` scan now also runs for `return_value` probes); a literal
boundary in the changed expression or an unresolved boundary input keeps the
existing reading; a related test that never names the owner and calls no other
related test cannot call the owner and contributes neither a run nor its table
rows (this skipping is shared with the #7970 short-circuit rule). The reading
also declines, for the predicate and the `return_value` probe alike, when any
indexed file rebinds `assert`, `assert_eq` or `assert_ne` (a `macro_rules!`
definition, an import, or a glob or `#[macro_use]` that may bring one in): it
takes `assert_eq!(owner(..), want)` as a comparison by the macro's name, and a
rebound name may compare nothing (#10386). This is a workspace-wide condition,
separate from rule 4's reading of the call sites. It is conservative: the
scan also records any non-std macro call whose arguments mention those names
(`proptest! { .. }`), so one such call anywhere withholds the reading.

Anything else keeps its existing reading. The rule decides that the rows reach
and separate the mutations and that the chain is the returned value; it grants
no oracle strength, which stays the reveal stage's judgment.

## Required Evidence

- Positive: `ships_only_when_paid_and_in_stock` (rows `(true,true)`,
  `(true,false)`, `(false,true)`) on `in_stock && paid` reads infection
  `yes`.
- Negatives: a single row, a test pinning only `(true, true)` and `(false,
  false)`, a loop-fed argument (`for banned in [true, false]`) with a surviving mutant that must not read `exposed`, an owner with another
  caller, a comparison operand and an owner body with a leading statement
  each keep `infection_unknown`; the constant table loop above reads `yes` with
  the same rows as direct calls, while a table that can skip a row (`continue`),
  an unasserted call, a computed cell, a short row, a one-row table and a
  property loop over inputs stay `infection_unknown`; rows in an `#[ignore]`d test, under `if false`, in an uncalled closure, or asserted through `r == r` or `|| true` are not counted and do not read `exposed`; the same three rows with `assert_eq` redefined by a `macro_rules!` that discards its operands, in the test file or in another file, keep `infection_unknown` and do not read `exposed`.

## Known Limits

- Helper-fed rows and tables other than the constant bool-tuple loop above
  are not read here; they stay `infection_unknown`.
- The rows must separate the listed one-step mutations. Multi-step mutations
  are not claimed.
- Process success, oracle strength and propagation stay separate axes.

## Non-Goals

- Runtime mutation proof or sufficiency claims.
- Reading `if`/`match` bool logic, comparison chains or mixed operators.

## Acceptance Examples

1. `fn can_ship(paid: bool, in_stock: bool) -> bool { in_stock && paid }`
   with a test asserting `can_ship(true, true)`, `!can_ship(true, false)` and
   `!can_ship(false, true)` has infection `yes`.
2. The same owner pinned only at `can_ship(true, true)` and
   `can_ship(false, false)` keeps `infection_unknown`.
3. The same owner pinned by the three rows but also called by a wrapper in
   production code keeps `infection_unknown`.

## Test Mapping

- `crates/ripr/src/analysis/classify/owner_pin/short_circuit/tests.rs`:
  `truth_table_rows_must_separate_every_one_step_mutant`.
- `crates/ripr/tests/bool_truth_table_infection.rs`.
- `fixtures/rust-verdict-corpus/cases/grid-bool-exact`.

## Implementation Mapping

- `crates/ripr/src/analysis/classify/infection.rs`:
  `boolean_truth_table_is_exercised`, `owner_literal_runs`.
- `crates/ripr/src/analysis/classify/owner_pin/short_circuit.rs`:
  `ShortCircuitTail::runs_tell_apart_one_step_mutants`.

## Metrics

- `unit_test_pass_rate`: the tests above are required Rust tests.
