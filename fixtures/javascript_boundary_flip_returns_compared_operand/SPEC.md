# Fixture: javascript_boundary_flip_returns_compared_operand

Spec: RIPR-SPEC-0027
Spec: RIPR-SPEC-0108

## Given

A plain JavaScript `clamp(value, lo, hi)` whose first guard is
`if (value < lo) return lo;`. Its only Vitest test checks
`clamp(-5, 0, 10)` with an exact `toBe(0)`.

## When

The guard changes to `if (value <= lo) return lo;` (#17779). Run:

```bash
cargo xtask fixtures javascript_boundary_flip_returns_compared_operand
```

## Then

The edit only moves the input `value == lo` into the guarded branch, and
that branch returns `lo`, which equals `value` there. Here the code after the
guard also returns `value`, so no test can tell the two versions apart. The
finding reads `weakly_exposed`, names no missing discriminator, emits no
repair packet, and asks the reader to check by hand what the code after the
guard returns at that input.

## Must Not

- Emit a ready repair packet asking for a `value == lo` assertion.
- Read the change as `exposed` from the exact oracle on `clamp(-5, 0, 10)`.
- Claim a runtime result from this static fixture.
