# Fixture: python_guard_negated_group_false_weakly_exposed

Spec: RIPR-SPEC-0260

## Given

`shipping_label` returns under `if not (weight is None or express):` and otherwise returns `"priority"`. The edit changes the guarded return from `"standard"` to `"economy"`. The test asserts `shipping_label(None, False) == "priority"` and `shipping_label(2, True) == "priority"`. The grouped condition holds for both inputs, so its negation is false and the test passes on the old and the new code.

## When

`cargo xtask fixtures python_guard_negated_group_false_weakly_exposed`

## Then

The finding reads `weakly_exposed` with the guard as the missing input: the group is read as its own condition for each call, and `not` reverses it (#17965).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:7479d6e0 -> weakly_exposed
```

## Must Not

Credit an edit under `if not (A or B):` as `exposed` when `A or B` holds for every strong related call.
