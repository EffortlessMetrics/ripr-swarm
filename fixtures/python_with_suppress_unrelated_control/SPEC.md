# Fixture: python_with_suppress_unrelated_control

Spec: RIPR-SPEC-0238

## Given

`price` changes `return n * 3` to `return n * 4`. The only test asserts `price(2) == 6` inside `with contextlib.suppress(KeyError):`. `KeyError` does not catch `AssertionError`, so the real test fails on the new code.

## When

`cargo xtask fixtures python_with_suppress_unrelated_control`

## Then

The finding stays `exposed`: a `suppress` of a builtin type that does not catch `AssertionError` keeps the body's assertion (rule 23, #17971). This is the control for `python_with_suppress_swallowed_assert`.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:b54b5c85 -> exposed
```

## Must Not

Withdraw credit because the assertion sits under some `with` block.
