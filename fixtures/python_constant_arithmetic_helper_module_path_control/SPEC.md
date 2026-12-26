# Fixture: python_constant_arithmetic_helper_module_path_control

Spec: RIPR-SPEC-0028

## Given

The same divisor change as `python_constant_arithmetic_no_exposed_credit`:
`months` changes `return round(days / 30.5)` to `return round(days / 30.4)`.
`tests/helpers.py` binds `BIG = months(137)`; the test imports `BIG` from it and asserts `months(31) == 1` and `BIG == 5`.

## When

`cargo xtask fixtures python_constant_arithmetic_helper_module_path_control`

## Then

The finding stays `exposed`: the suite reaches `months` with `137` through a test helper module,
where `/30.5` gives `4` and `/30.4` gives `5`, so it fails on the old code.
The #16973 gate fails closed on imports: it demotes only when a related test
file imports nothing but the owner's module under its own names, the standard
library and pytest (#17164 review).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:d77f5c93 -> exposed
```

## Must Not

Read the finding `weakly_exposed` or name `137` as a missing input while the
suite passes it through a test helper module.
