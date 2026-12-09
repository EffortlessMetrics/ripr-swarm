# Fixture: python_boundary_asserted_call_control

Spec: RIPR-SPEC-0028

## Given

`Cache.expire` changes `if now < deadline:` to `if now <= deadline:`. The test calls `cache.expire(1, 3)` as a bare statement, off the boundary, and then asserts `assertEqual([], cache.expire(3, 3))`, on the boundary. The test fails on the old code and passes on the new code.

## When

`cargo xtask fixtures python_boundary_asserted_call_control`

## Then

The finding stays `exposed`: the exact assertion reads the call that places `now == deadline` (boundary rule, #18243).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_shop.py:python_preview:6d4d75d5 -> exposed
```

## Must Not

Withhold the credit of an exact assertion on the boundary call because another call of the test is discarded.
