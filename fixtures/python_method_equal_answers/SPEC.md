# Fixture: python_method_equal_answers

Spec: RIPR-SPEC-0238

## Given

`total + 1 > self.limit` becomes `total + 1 >= self.limit` in a method. The only
test passes `3`, far from the limit of the `Cart(1000)` it builds, so both versions
return `False`.

## When

`cargo xtask fixtures python_method_equal_answers`

## Then

The finding is `weakly_exposed`. It names `Cart(1000).is_large(3)` and its one
value.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:8aacd0d9 -> weakly_exposed
```

## Must Not

Do not read `exposed` from an exact assertion on a value the edit leaves as it
was.
