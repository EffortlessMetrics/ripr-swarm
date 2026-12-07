# Fixture: python_constant_arithmetic_alias_path_control

Spec: RIPR-SPEC-0028

## Given

The same divisor change as `python_constant_arithmetic_no_exposed_credit`:
`months` changes `return round(days / 30.5)` to `return round(days / 30.4)`.
The test file imports the owner a second time as `m` and binds `EXPECTED = m(137)` at module scope; a test asserts `months(31) == 1` and `EXPECTED == 5`.

## When

`cargo xtask fixtures python_constant_arithmetic_alias_path_control`

## Then

The finding stays `exposed`: the suite reaches `months` with `137` through an import alias,
where `/30.5` gives `4` and `/30.4` gives `5`, so it fails on the old code.
The import alone does not keep it: the #16973 gate accepts the owner under a
spelling the row reader resolves, such as `from src.lib import months as m`.
It keeps the verdict because the file calls the owner at module scope
(`EXPECTED = m(137)`), outside any test function, where no row reads the
input (#17164 review).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:d77f5c93 -> exposed
```

## Must Not

Read the finding `weakly_exposed` or name `137` as a missing input while the
suite passes it through an import alias.
