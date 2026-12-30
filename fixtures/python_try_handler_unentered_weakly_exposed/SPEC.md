# Fixture: python_try_handler_unentered_weakly_exposed

Spec: RIPR-SPEC-0260

## Given

`to_int` wraps `r = int(s)` in a `try` and its `except ValueError` handler changes `r = -1` to `r = -2`. The only test asserts `to_int("4") == 4`. `int("4")` completes, so the handler never runs and the test passes on the old and the new code.

## When

`cargo xtask fixtures python_try_handler_unentered_weakly_exposed`

## Then

The finding reads `weakly_exposed` and names `int(s) raises` as the missing input: every strong related call lets the `try` body finish, so no observed input enters the handler (#17965).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:c3759f1c -> weakly_exposed
```

## Must Not

Credit an edit inside an `except` handler as `exposed` from a strong assertion when every observed input provably completes the `try` body.
