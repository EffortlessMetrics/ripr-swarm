# Fixture: python_expected_matcher_only_weakly_exposed

Spec: RIPR-SPEC-0238

## Given

`price` changes `n * 3` to `n * 4`. The only test asserts `price(2) == Anything()`, where `Anything` is a class defined in the test file whose `__eq__` returns `True` for every compared value. The test passes on the old and the new code.

## When

`cargo xtask fixtures python_expected_matcher_only_weakly_exposed`

## Then

The finding is `weakly_exposed`: a proven permissive hand-written matcher pins no value, so the equality is a weak relational check (rule 1, #17967).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:b54b5c85 -> weakly_exposed
```

## Must Not

Grade an equality against a proven permissive matcher object as an exact value and credit the change as `exposed`.
