# Fixture: python_unrun_function_names_owner_control

Spec: RIPR-SPEC-0028

## Given

`total` changes `size % 3` to `size % 4`. The control of `python_unrun_function_names_owner`: the same file, but a second test calls the helper, whose `total(3) == 0` fails on the new code (#22204).

## When

`cargo xtask fixtures python_unrun_function_names_owner_control`

## Then

The finding is `exposed`.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_calc.py:python_preview:d8c08e76 -> exposed
```

## Must Not

Withhold credit from a helper that a test calls.
