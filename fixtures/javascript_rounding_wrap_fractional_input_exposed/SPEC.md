# Fixture: javascript_rounding_wrap_fractional_input_exposed

Spec: RIPR-SPEC-0248
Spec: RIPR-SPEC-0108

## Given

The `javascript_rounding_wrap_whole_input` module with a second test that
asserts `clamp(5.5, 0, 10)` equals `5.5`.

## When

The returned `value` is wrapped in `Math.trunc`. Run:

```bash
cargo xtask fixtures javascript_rounding_wrap_fractional_input_exposed
```

## Then

`Math.trunc(5.5)` is `5`, not `5.5`, so the fractional input tells the two
versions apart; the positive control for #17778 keeps `exposed`.

## Must Not

- Withdraw the credit when a tested input is fractional.
- Claim a runtime result from this static fixture.
