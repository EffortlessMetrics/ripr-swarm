# Fixture: python_any_changed_key

Spec: RIPR-SPEC-0238

## Given

The return changes from `{"a": n}` to `{"b": n}`. The test imports `ANY` in the function and expects the old key. It passes before the edit and fails after it.

## When

`cargo xtask fixtures python_any_changed_key`

## Then

The changed return reads `exposed`. Exactly one set of keys matches the assertion.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:46b3bccc -> exposed
```

## Must Not

Report that `ANY` fixes the value under `"a"`.
