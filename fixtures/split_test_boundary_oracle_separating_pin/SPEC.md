# Fixture: split_test_boundary_oracle_separating_pin

Spec: RIPR-SPEC-0186

Owner: analysis-fixtures

Issue: #19481

## Given

The diff moves `gate` from `input > 100` to `input > 102`, so only inputs
101 and 102 separate the old and new owner; neither equals a threshold of
the other side. `boundary` calls `gate` at 101 and 103 and asserts nothing.
`far` asserts `gate(101) == false`, the new value at the separating
intermediate input.

Reverting `> 102` to `> 100` flips `gate(101)` from false to true, so the
`far` assertion discriminates the change even though 101 equals neither
threshold.

These assertions are intentional analyzed fixture input, governed by the
existing `fixtures/**` source-input policy.

The non-separating twin (`assert_eq!(gate(100), true)` on a `> 10` to `>= 10`
move) is pinned by `fixtures/split_test_boundary_oracle`, which stays below
`exposed`.

## When

```bash
cargo xtask fixtures split_test_boundary_oracle_separating_pin
```

The public diff analysis examines the changed predicate on `src/lib.rs`.

## Then

The `return_value` finding reads `exposed`: the asserted whole-return pin on
the separating intermediate input discriminates the returned comparison. A
blanket same-test boundary-pairing requirement would wrongly withhold this
credit, because 101 equals no threshold (#19479, #9147).

The predicate finding reads below `exposed`: no related test feeds the new
boundary value, so infection names the missing `input == 102`
equality-boundary check even though the `far` oracle is strong.

The honesty corpus independently requires the `return_value` promotion even
if a golden is changed.

## Must Not

- Credit helper-call assertions (#4574 / #4715).
- Change proximity-only oracle credit (#4486).
- Change bare-name method relation (#4760).
- Withhold a separating intermediate input for equalling no threshold.
- Claim sink identity, population accuracy, or runtime adequacy.
