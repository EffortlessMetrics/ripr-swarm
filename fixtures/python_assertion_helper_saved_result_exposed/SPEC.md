# Fixture: python_assertion_helper_saved_result_exposed

Spec: RIPR-SPEC-0028

## Given

`return balance < 0` becomes `return balance <= 0`. The test calls its helper `verify(0, False)`. The helper saves the result of `is_debt(balance)` and asserts on it, so the test fails on the edit.

## When

`cargo xtask fixtures python_assertion_helper_saved_result_exposed`

## Then

The finding reads `exposed`: the test runs `assert is_debt(0) == False`, at the value where the edit changes the answer (#21506).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:bfea30b1 -> exposed
```

## Must Not

Report that no test reaches the line because the assertion is in a helper of the test's own file.
