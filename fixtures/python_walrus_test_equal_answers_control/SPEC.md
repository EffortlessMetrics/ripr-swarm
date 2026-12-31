# Fixture: python_walrus_test_equal_answers_control

Spec: RIPR-SPEC-0238

## Given

`pick` binds a name in the test of its `if`. The test calls `pick(3)`, for which the versions return 5 and 6.

## When

`return size + 2` becomes `return size * 2`.

## Then

One `exposed` finding: the result changes and the test fails.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:dcdbc936 -> exposed
```

## Must Not

Lower a change that the test notices.
