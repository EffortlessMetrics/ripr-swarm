# Fixture: returned_comparison_panic_guard

Spec: RIPR-SPEC-0186

Owner: analysis-fixtures

Issue: #20216

## Given

The diff changes `gate` from `>` to `>=`, the whole tail of a `-> bool`
owner. `boundary` panics when `gate(10)` is false, and `far` pins
`gate(100) == true`.

Reverting `>=` to `>` fails `boundary` at `gate(10)`.

These tests are intentional analyzed fixture input, governed by the existing
`fixtures/**` source-input policy.

## When

```bash
cargo xtask fixtures returned_comparison_panic_guard
```

## Then

Both the `predicate` and the `return_value` finding read `exposed`: the
panic guard is the boundary check, and the discriminate summary names it
rather than the far assertion. The honesty corpus requires the `return_value`
finding to promote.

## Must Not

- Demote a returned comparison whose boundary result a test panics on.
- Attribute the credit to the far assertion.
- Claim runtime adequacy.
