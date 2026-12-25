# Fixture: python_guard_and_before_call_false_weakly_exposed

Spec: RIPR-SPEC-0260

## Given

`display_name` returns under `if name is not None and name.strip():` and otherwise returns `fallback`. The edit changes the guarded return from `"user"` to `"member"`. The test asserts `display_name(None, "guest") == "guest"`. `name is not None` is false for that input, so Python never evaluates `name.strip()` and the test passes on the old and the new code.

## When

`cargo xtask fixtures python_guard_and_before_call_false_weakly_exposed`

## Then

The finding reads `weakly_exposed` with the guard as the missing input: the operand ahead of the call is read with the call's own values, and it is false for the only observed input (#17965).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:6c6d3392 -> weakly_exposed
```

## Must Not

Credit an edit under `if A and CALL:` as `exposed` when `A` holds no call or walrus and is false for every strong related call.
