# Fixture: python_constant_arithmetic_no_exposed_credit

Spec: RIPR-SPEC-0028

## Given

`months` changes `return round(days / 30.5)` to `return round(days / 30.4)`.
The only test calls `months(31)` and `months(61)` and asserts each exact
result. Both divisors round `31` to `1` and `61` to `2`, so the suite passes
before and after the edit; `months(137)` is `4` under `/30.5` and `5` under
`/30.4`.

## When

`cargo xtask fixtures python_constant_arithmetic_no_exposed_credit`

## Then

The finding is `weakly_exposed`, not `exposed`: every strong related call
passes a value both expressions evaluate alike. The missing discriminator
names a value the two expressions evaluate differently, with `137` as the
example the rule finds. This is a #16973 false-exposed correction.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:d77f5c93 -> weakly_exposed
```

## Must Not

Promote the finding to `exposed` while every strong related call passes a
value both versions of the expression evaluate alike. The governed
RIPR-SPEC-0108 honesty corpus independently forbids promotion.
