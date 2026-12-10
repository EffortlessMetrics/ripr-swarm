# Fixture: javascript_boundary_flip_returns_other_value

Spec: RIPR-SPEC-0027
Spec: RIPR-SPEC-0108

## Given

A plain JavaScript `clamp(value, lo, hi)` whose first guard is
`if (value < lo) return lo - 1;`. Its only Vitest test checks
`clamp(-5, 0, 10)` with an exact `toBe(-1)`.

## When

The guard changes to `if (value <= lo) return lo - 1;` (#17779 control).
Run:

```bash
cargo xtask fixtures javascript_boundary_flip_returns_other_value
```

## Then

At `value == lo` the old version returns `value` and the new one returns
`lo - 1`, so a test at that input tells them apart. The finding reads
`weakly_exposed` and keeps the `value == lo` missing discriminator and its
repair packet.

## Must Not

- Drop the boundary discriminator because the branch returns an expression
  over a compared operand.
- Read the change as `exposed` without a test at `value == lo`.
- Claim a runtime result from this static fixture.
