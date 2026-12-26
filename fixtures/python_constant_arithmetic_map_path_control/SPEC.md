# Fixture: python_constant_arithmetic_map_path_control

Spec: RIPR-SPEC-0028

## Given

The same divisor change as `python_constant_arithmetic_no_exposed_credit`:
`months` changes `return round(days / 30.5)` to `return round(days / 30.4)`.
The test asserts `months(31) == 1` directly and `list(map(months, [137])) == [5]`, passing the owner to `map` as a value.

## When

`cargo xtask fixtures python_constant_arithmetic_map_path_control`

## Then

The finding stays `exposed`: the test reaches `months` with `137` through `map`,
where `/30.5` gives `4` and `/30.4` gives `5`, so it fails on the old code.
The row reader reads only direct owner calls, so the #16973 gate does not
demote a finding when a test reaches the owner any other way (#17164 review).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:d77f5c93 -> exposed
```

## Must Not

Read the finding `weakly_exposed` or name `137` as a missing input while a
test passes it through `map`.
