# Fixture: python_method_one_call_apart

Spec: RIPR-SPEC-0238

## Given

`total + 1 > self.limit` becomes `total + 1 >= self.limit` in a method. The only
test passes `999`, one below the limit of the `Cart(1000)` it builds, so only the old
version returns `False`.

## When

`cargo xtask fixtures python_method_one_call_apart`

## Then

The finding is `exposed`.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:8aacd0d9 -> exposed
```

## Must Not

Do not lower a finding whose test gets two answers.
