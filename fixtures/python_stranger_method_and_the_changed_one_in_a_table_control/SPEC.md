# Fixture: python_stranger_method_and_the_changed_one_in_a_table_control

Spec: RIPR-SPEC-0238

## Given

The same change as `python_stranger_method_from_a_table`, but one row of the
table holds an object of the changed class, and that row fails on the old code.

## When

`cargo xtask fixtures python_stranger_method_and_the_changed_one_in_a_table_control`

## Then

The finding stays `exposed`: one row runs the changed method.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_shop_errors.py:python_preview:v1-96cd62d8 -> exposed
```

## Must Not

Do not withhold credit because the other rows build another class.
