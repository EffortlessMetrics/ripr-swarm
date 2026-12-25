# Fixture: python_round_expression_interpolation_control

Spec: RIPR-SPEC-0028

## Given

The same interpolated rounding change as
`python_round_expression_interpolation`: `pretty_size` changes its megabyte
branch from `round(size / 1024 / 1024, 2)` to
`round(size / 1024 / 1024, 0)` inside an f-string. The parametrized test
adds one input just above one megabyte, `1024 * 1024 + 5243`.

## When

`cargo xtask fixtures python_round_expression_interpolation_control`

## Then

The finding stays `exposed`: the added input renders `1.01 MB` with two
digits and `1.0 MB` with zero digits, so the exact-value assertion fails on
the old code. One discriminating call is enough; the #16973 rule demotes a
finding only when every strong related call evaluates alike.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:v1-72257b65 -> exposed
```

## Must Not

Downgrade the finding because the other parametrized rows evaluate alike.
