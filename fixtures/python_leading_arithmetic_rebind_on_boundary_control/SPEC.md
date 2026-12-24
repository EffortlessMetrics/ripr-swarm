# Fixture: python_leading_arithmetic_rebind_on_boundary_control

Spec: RIPR-SPEC-0028

## Given

`tier(percent, scale)` opens with `percent = max(0, min(percent, 100)) * scale` and then tests `if percent > 50:`. The edit changes the comparison to `percent >= 50`. The test asserts `tier(5, 10) == "low"`.

## When

`cargo xtask fixtures python_leading_arithmetic_rebind_on_boundary_control`

## Then

The finding reads `exposed`: the compared value is `max(0, min(5, 100)) * 10 = 50`, where the old comparison is false and the new one true, so the test fails on the new code (#20310).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:20c5a7fa -> exposed
```

## Must Not

Withhold credit from a call whose computed value splits the old and the new comparison.
