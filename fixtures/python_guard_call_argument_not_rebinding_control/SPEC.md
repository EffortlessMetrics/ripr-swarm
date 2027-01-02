# Fixture: python_guard_call_argument_not_rebinding_control

Spec: RIPR-SPEC-0260

## Given

The same `singular` and the same edit as `python_guard_call_argument_not_rebinding`: the early `return word` for the empty word becomes `return None`, below `rank = rank_of(word, {})`. Here a second test asserts `singular("") == ""`, which fails on the new version (#23254).

## When

`cargo xtask fixtures python_guard_call_argument_not_rebinding_control`

## Then

The finding is `exposed`: one tested input enters `word == ""` and its exact assertion reads the changed return.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_words.py:python_preview:cebf9ff9 -> exposed
```

## Must Not

Withhold the credit because the call above the guard names the parameter.
