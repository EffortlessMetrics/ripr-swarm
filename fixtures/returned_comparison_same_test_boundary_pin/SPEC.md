# Fixture: returned_comparison_same_test_boundary_pin

Spec: RIPR-SPEC-0186

Owner: analysis-fixtures

Issue: #16114

## Given

The diff changes `gate` from `>` to `>=`, the whole tail of a `-> bool`
owner. `boundary` asserts `gate(10) == true` and `gate(9) == false`, so one
test holds an exact whole-return pin on the boundary input. `far` also pins
`gate(100) == true`.

Reverting `>=` to `>` fails `boundary` at `gate(10)`.

These assertions are intentional analyzed fixture input, governed by the
existing `fixtures/**` source-input policy.

This is the control for `split_test_boundary_oracle`, whose boundary calls
carry no oracle and whose only oracle is far from the boundary.

## When

```bash
cargo xtask fixtures returned_comparison_same_test_boundary_pin
```

## Then

Both the `predicate` and the `return_value` finding read `exposed`: the same
test feeds the boundary input and holds an exact oracle on that call's
result. The honesty corpus requires the `return_value` finding to promote.

## Must Not

- Demote a returned comparison whose boundary input and whole-return pin sit
  in one test.
- Claim runtime adequacy.
