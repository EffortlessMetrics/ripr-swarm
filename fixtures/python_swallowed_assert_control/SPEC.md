# Fixture: python_swallowed_assert_control

Spec: RIPR-SPEC-0238

## Given

The exact-value controls for `python_swallowed_assert`: a plain `assert` and an
`assert` inside a `with open(...)` block, which swallows nothing (#17971).

## When

Each owner's return changes from `x * 3` to `x * 4`. The fixture input is the
after-edit tree.

## Then

Both changed owners stay `exposed`.

(Classes are checked against `expected/check.json` by `check-fixture-contracts`.)

```expected-classes
probe:swallow_fees.py:python_preview:5ea5aaba -> exposed
probe:swallow_fees.py:python_preview:156c3e30 -> exposed
```

## Must Not

Downgrade an assertion under a context manager that does not swallow
`AssertionError`.
