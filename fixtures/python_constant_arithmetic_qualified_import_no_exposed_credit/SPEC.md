# Fixture: python_constant_arithmetic_qualified_import_no_exposed_credit

Spec: RIPR-SPEC-0028

## Given

The same divisor change as `python_constant_arithmetic_no_exposed_credit`:
`months` changes `return round(days / 30.5)` to `return round(days / 30.4)`.
The test does `import src.lib` and asserts `src.lib.months(31) == 1` and `src.lib.months(61) == 2`.

## When

`cargo xtask fixtures python_constant_arithmetic_qualified_import_no_exposed_credit`

## Then

The finding reads `weakly_exposed`, as in
`python_constant_arithmetic_no_exposed_credit`: both qualified calls pass
values the two divisors round alike, and the row reader resolves the
qualified spelling. The path check accepts a plain import of the owner's own
module and reads `src.lib.months(...)` as a direct owner call, so it keeps the
demotion it proves (#17164 review).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:d77f5c93 -> weakly_exposed
```

## Must Not

Read the finding `exposed` because the test spells the owner through its
module rather than a `from` import.
