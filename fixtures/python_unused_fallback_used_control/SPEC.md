# Fixture: python_unused_fallback_used_control

Spec: RIPR-SPEC-0028

## Given

The same owner and edit as `python_unused_fallback_not_credited`. The only test asserts `take_limit({}) == 20`. The dict lacks the key, so the fallback is the result: the test fails on the old code and passes on the new code.

## When

`cargo xtask fixtures python_unused_fallback_used_control`

## Then

The finding stays `exposed`: an observed call uses the fallback (#17965).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:9badccc9 -> exposed
```

## Must Not

Withhold credit for a fallback edit when an observed call uses the fallback.
