# Fixture: python_any_conftest_import

Spec: RIPR-SPEC-0238

## Given

The return grows from `[n]` to `[n, n]`. The test compares it with
`[ANY]`. Both revisions fail to load `tests/conftest.py` because it
imports a missing module. Removing that file lets the assertion pass on
the old return and fail on the new one.

## When

`cargo xtask fixtures python_any_conftest_import`

## Then

Keep the weak relational check. A bare import in a conftest on the
test's path can stop collection before the assertion runs.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:8598653e -> weakly_exposed
```

## Must Not

Credit the change in length when the conftest may prevent the test from running.
