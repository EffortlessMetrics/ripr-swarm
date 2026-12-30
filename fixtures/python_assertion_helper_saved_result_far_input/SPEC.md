# Fixture: python_assertion_helper_saved_result_far_input

Spec: RIPR-SPEC-0028

## Given

`return balance < 0` becomes `return balance <= 0`. The test calls its helper `verify(500, False)`. The helper saves the result of `is_debt(balance)` and asserts on it. The test passes on both versions.

## When

`cargo xtask fixtures python_assertion_helper_saved_result_far_input`

## Then

The finding reads `weakly_exposed`: the helper is read, and its input is far from the boundary (#21506).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:bfea30b1 -> weakly_exposed
```

## Must Not

Credit a test for asserting through a helper when its input gives the same answer on both versions.
