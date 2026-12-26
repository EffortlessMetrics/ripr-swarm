# Fixture: python_raises_later_guard_control

Spec: RIPR-SPEC-0224

## Given

`total` computes `limit = a + 4`, changed to `a + 3`, then raises `ValueError("over the limit")` when `b > limit`. The test pins `pytest.raises(ValueError, match="over the limit")` on `total(1, 5)`, which raises only on the new code.

## When

`cargo xtask fixtures python_raises_later_guard_control`

## Then

The finding stays `exposed`: a `raise` follows the changed assignment, so the exception assertion stays applicable (family-relevant selection item 1, #17974).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:e8b734f0 -> exposed
```

## Must Not

Withhold the credit of an exception assertion on a raise that follows the changed line.
