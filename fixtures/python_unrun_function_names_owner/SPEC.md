# Fixture: python_unrun_function_names_owner

Spec: RIPR-SPEC-0028

## Given

`total` changes `size % 3` to `size % 4`. The only test asserts `total(2) == 2`, which holds on both versions. The test file also defines `spare`, which asserts `total(3) == 0`, but nothing calls `spare` and pytest does not collect it (#22204).

## When

`cargo xtask fixtures python_unrun_function_names_owner`

## Then

The finding is `weakly_exposed`: the body of a function that nothing runs passes no input to `total`.

Why the cards: the one assertion names the owner directly and cannot tell the versions apart, so the finding carries one `Direct` repair card.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_calc.py:python_preview:d8c08e76 -> weakly_exposed
```

## Must Not

Report `exposed` because code that never runs names the changed function.
