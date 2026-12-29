# Fixture: python_guard_negated_group_true_control

Spec: RIPR-SPEC-0260

## Given

The same owner as `python_guard_negated_group_false_weakly_exposed`: the edit changes the return under `if not (weight is None or express):` from `"standard"` to `"economy"`. The test asserts `shipping_label(2, False) == "economy"`. Neither grouped operand holds for that input, so the call enters the arm and tells the old code from the new.

## When

`cargo xtask fixtures python_guard_negated_group_true_control`

## Then

The finding keeps `exposed`: the grouped condition is false for a strong related call, so its negation holds (#17965).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:7479d6e0 -> exposed
```

## Must Not

Withhold credit from an edit under `if not (A or B):` when an observed input makes both `A` and `B` false.
