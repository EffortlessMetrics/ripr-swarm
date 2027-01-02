# Fixture: python_loop_condition_same_answer_weakly_exposed

Spec: RIPR-SPEC-0260

## Given

`tally` walks `xs` with `for x in xs: if x >= 10:` (edited from `if x > 10:`). The only test asserts `tally([15, 3]) == 1`. Both conditions count `15` and skip `3`, so the loop takes the same path and the test passes on the old and the new code.

## When

`cargo xtask fixtures python_loop_condition_same_answer_weakly_exposed`

## Then

The finding reads `weakly_exposed` and names `10 in xs` as the missing check: every element the strong related call passes gets the same answer from the old and the new comparison (#23715).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:cdfd911a -> weakly_exposed
```

## Must Not

Credit an edited comparison on a loop element as `exposed` from a strong assertion when no observed element is decided differently by the old and the new comparison.
