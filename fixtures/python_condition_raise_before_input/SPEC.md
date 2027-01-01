# Fixture: python_condition_raise_before_input

Spec: RIPR-SPEC-0028

## Given

`label` widens `n > 5` to `n >= 5`. The only call with `n == 5` passes a string for `k`, so `k += 1` raises before the condition on both versions.

## When

`cargo xtask fixtures python_condition_raise_before_input`

## Then

The finding is `weakly_exposed` and names the step that raises first (#20271).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_shop.py:python_preview:941e32dd -> weakly_exposed
```

## Must Not

Credit a boundary input from a call asserted to raise before the changed condition.
