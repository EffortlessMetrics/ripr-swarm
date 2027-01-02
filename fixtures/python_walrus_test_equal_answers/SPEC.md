# Fixture: python_walrus_test_equal_answers

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`pick` binds a name in the test of its `if`. The test calls `pick(2)`, for which both versions return 4.

## When

`return size + 2` becomes `return size * 2`.

## Then

One `weakly_exposed` finding: the test passes on both versions (#23566).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:dcdbc936 -> weakly_exposed
```

## Must Not

Credit a test that every version passes.
