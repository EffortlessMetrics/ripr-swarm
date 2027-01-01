# Fixture: python_unpassed_keyword_arm_partial_control

Spec: RIPR-SPEC-0260

## Given

The same change as `python_unpassed_keyword_arm`, but a `partial` in the test
file passes `limit=1`, and its test fails on the old code.

## When

`cargo xtask fixtures python_unpassed_keyword_arm_partial_control`

## Then

The finding stays `exposed`: the keyword is passed, though no call of
`parse_cookie` spells it.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_cookies.py:python_preview:e7035d4f -> exposed
```

## Must Not

Do not withhold credit because the direct calls leave the keyword out.
