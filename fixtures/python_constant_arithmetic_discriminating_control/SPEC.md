# Fixture: python_constant_arithmetic_discriminating_control

Spec: RIPR-SPEC-0028

## Given

The same divisor change as `python_constant_arithmetic_no_exposed_credit`:
`months` changes `return round(days / 30.5)` to `return round(days / 30.4)`.
The test calls `months(31)` and `months(137)` and asserts each exact result
of the new code.

## When

`cargo xtask fixtures python_constant_arithmetic_discriminating_control`

## Then

The finding stays `exposed`: `round(137 / 30.5)` is `4` and
`round(137 / 30.4)` is `5`, so the exact-value assertion fails on the old
code. One discriminating call is enough; the #16973 rule demotes a finding
only when every strong related call evaluates alike.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:d77f5c93 -> exposed
```

## Must Not

Downgrade the finding because another call (`months(31)`) evaluates alike.
