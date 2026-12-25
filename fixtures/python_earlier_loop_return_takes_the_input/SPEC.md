# Fixture: python_earlier_loop_return_takes_the_input

Spec: RIPR-SPEC-0260

## Given

`pairs` returns from inside `for x in xs:` and changes the return below the loop. The only test passes `[1, 2, 3]`, so it passes on the old and the new code.

## When

`cargo xtask fixtures python_earlier_loop_return_takes_the_input`

## Then

The finding reads `weakly_exposed` with missing input `not (len(xs) > 0)`.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:fd282dc5 -> weakly_exposed
```

## Must Not

Credit an edit below a loop that returns as `exposed` when every observed input enters the loop.
