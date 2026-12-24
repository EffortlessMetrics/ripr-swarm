# Fixture: python_leading_arithmetic_rebind_off_boundary

Spec: RIPR-SPEC-0028

## Given

`tier(percent, scale)` opens with `percent = max(0, min(percent, 100)) * scale` and then tests `if percent > 50:`. The edit changes the comparison to `percent >= 50`. The test asserts `tier(5, 2) == "low"`.

## When

`cargo xtask fixtures python_leading_arithmetic_rebind_off_boundary`

## Then

The finding reads `weakly_exposed`: the compared value is `max(0, min(5, 100)) * 2 = 10`, the old and the new comparison are both false for it, and the test passes on both versions (#20310).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:20c5a7fa -> weakly_exposed
```

## Must Not

Credit a changed comparison as `exposed` when the function rebinds the compared parameter by leading closed integer arithmetic and every call's computed value gives the old and the new comparison the same result.
