# Fixture: python_with_suppress_swallowed_assert

Spec: RIPR-SPEC-0238

## Given

`price` changes `return n * 3` to `return n * 4`. The only test asserts `price(2) == 6` inside `with contextlib.suppress(AssertionError):`. The real test passes on the old and the new code.

## When

`cargo xtask fixtures python_with_suppress_swallowed_assert`

## Then

The finding is `weakly_exposed`: the block absorbs the assertion's failure, so the assertion is not read (rule 23, #17971).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:b54b5c85 -> weakly_exposed
```

## Must Not

Credit the change as `exposed` through an assertion whose failure is absorbed.
