# Fixture: python_loop_fallthrough_entered_control

Spec: RIPR-SPEC-0260

## Given

The same owner and edit as `python_loop_fallthrough_unentered_weakly_exposed`. The only test asserts `find([1, 2], 9) == -1`. No element equals `9`, so the fall-through runs: the test passes on the old code and fails on the new code.

## When

`cargo xtask fixtures python_loop_fallthrough_entered_control`

## Then

The finding stays `exposed`: an observed input reaches the fall-through return, so the loop entry rule does not engage (#17965).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:a3f911a2 -> exposed
```

## Must Not

Withhold credit for a fall-through edit when an observed input makes the loop complete without returning, or when static evidence cannot prove that none does.
