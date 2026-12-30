# Fixture: python_boundary_discarded_call_weakly_exposed

Spec: RIPR-SPEC-0028

## Given

`Cache.expire` changes `if now < deadline:` to `if now <= deadline:`. The test calls `cache.expire(3, 3)` as a bare statement, on the boundary, and then asserts `assertEqual([], cache.expire(1, 3))`, off the boundary. The test passes on the old and the new code.

## When

`cargo xtask fixtures python_boundary_discarded_call_weakly_exposed`

## Then

The finding is `weakly_exposed` and names the boundary as the missing check: the call that places `now == deadline` throws its result away, so it does not activate the boundary for the exact assertion on the other call (boundary rule, #18243).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_shop.py:python_preview:6d4d75d5 -> weakly_exposed
```

## Must Not

Credit the change as `exposed` because some call of the test sits on the boundary while the exact assertion reads another call.
