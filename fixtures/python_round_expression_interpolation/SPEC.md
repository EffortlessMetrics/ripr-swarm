# Fixture: python_round_expression_interpolation

Spec: RIPR-SPEC-0028

## Given

`pretty_size` changes its megabyte branch from
`round(size / 1024 / 1024, 2)` to `round(size / 1024 / 1024, 0)` inside an
f-string. The parametrized test covers one byte, one kilobyte and exactly one
megabyte (`1024 * 1024`). At one megabyte both digit counts render `1.0 MB`, so
the suite passes before and after the edit. An input just above one megabyte,
such as `1024 * 1024 + 5243`, renders `1.01 MB` with two digits and `1.0 MB`
with zero digits.

## When

`cargo xtask fixtures python_round_expression_interpolation`

## Then

The finding is `weakly_exposed`, not `exposed`: every strong related call
passes a size both expressions render alike. This is the mealie interpolated
`round` shape of the #16973 false-exposed correction.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:v1-72257b65 -> weakly_exposed
```

## Must Not

Promote the finding to `exposed` while every strong related call passes a
size both versions render alike. The governed RIPR-SPEC-0108 honesty corpus
independently forbids promotion.
