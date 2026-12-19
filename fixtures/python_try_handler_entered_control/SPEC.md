# Fixture: python_try_handler_entered_control

Spec: RIPR-SPEC-0260

## Given

The same owner and edit as `python_try_handler_unentered_weakly_exposed`. The only test asserts `to_int("x") == -1`. `int("x")` raises `ValueError`, so the handler runs: the test passes on the old code and fails on the new code.

## When

`cargo xtask fixtures python_try_handler_entered_control`

## Then

The finding stays `exposed`: an observed input enters the handler, so the entry rule does not engage (#17965).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:c3759f1c -> exposed
```

## Must Not

Withhold credit for a handler edit when an observed input makes the `try` body raise, or when static evidence cannot prove that none does.
