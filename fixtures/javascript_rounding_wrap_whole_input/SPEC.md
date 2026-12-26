# Fixture: javascript_rounding_wrap_whole_input

Spec: RIPR-SPEC-0248
Spec: RIPR-SPEC-0108

## Given

A plain JavaScript `clamp(value, lo, hi)` under node:test. Its only test
asserts `clamp(5, 0, 10)` equals `5` with `assert.equal`.

## When

The returned `value` is wrapped in `Math.trunc` (#17778). Run:

```bash
cargo xtask fixtures javascript_rounding_wrap_whole_input
```

## Then

The only tested input is whole, so `Math.trunc(5)` and `5` agree and the
exact assertion passes on both versions (`node --test` passes). The finding
reads `weakly_exposed` and asks for an input whose value is fractional.

## Must Not

- Read the change as `exposed` from the exact `assert.equal` oracle.
- Claim a runtime result from this static fixture.
