# Fixture: python_in_loop_if_entered_control

Spec: RIPR-SPEC-0260

## Given

The same owner and edit as `python_in_loop_if_unentered_weakly_exposed`. The only test asserts `count([1, -5]) == 13`. The element `-5` satisfies `x < 0`, so the changed line runs: the test passes on the old code and fails on the new code.

## When

`cargo xtask fixtures python_in_loop_if_entered_control`

## Then

The finding stays `exposed`: an observed element enters the `if` arm in the loop, so the in-loop entry rule does not engage (#17965).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:cd9c70fa -> exposed
```

## Must Not

Withhold credit for an in-loop arm edit when an observed element satisfies the arm's condition, or when static evidence cannot prove that none does.
