# Fixture: python_with_raises_dead_assert

Spec: RIPR-SPEC-0238

## Given

`price` changes `return n * 3` to `return n * 4`. The only test asserts `price(2) == 6` after `1 / 0` inside `with pytest.raises(ZeroDivisionError):`. The block is left at the division, so the assertion never runs and the real test passes on the old and the new code.

## When

`cargo xtask fixtures python_with_raises_dead_assert`

## Then

The finding is `weakly_exposed`: an assertion after the first statement of a `raises` block is not read (rule 23, #17971).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:b54b5c85 -> weakly_exposed
```

## Must Not

Credit the change as `exposed` through an assertion that sits behind the raising statement of a `raises` block.
