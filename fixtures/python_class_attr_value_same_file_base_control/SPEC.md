# Fixture: python_class_attr_value_same_file_base_control

Spec: RIPR-SPEC-0238

## Given

`Clock(Base)` changes its class attribute `_PER_YEAR` from `12` to `13`.
`Base` is a plain class defined once in the same file; none of its methods
reads the name. Only `years` reads it. The only test asserts `Clock(48).years(24) == 2`; `years` reads `_PER_YEAR`, so the real test fails on the new value.

## When

`cargo xtask fixtures python_class_attr_value_same_file_base_control`

## Then

The finding stays `exposed`: a related test calls a method that reads the changed attribute (#17970). This is the control for `python_class_attr_value_same_file_base_weakly_exposed`.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_clock.py:python_preview:c2429ba8 -> exposed
```

## Must Not

Withdraw credit from a test that calls a reader of the changed attribute.
