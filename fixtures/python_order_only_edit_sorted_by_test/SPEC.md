# Fixture: python_order_only_edit_sorted_by_test

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`pending` returns its jobs in order. The one test asserts `sorted(pending([2, 1])) == [1, 2]`.

## When

`return sorted(jobs)` becomes `return list(jobs)`.

## Then

One `weakly_exposed` finding: the test passes on both versions, since it sorts the result itself (#23231).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:app_svc.py:python_preview:c2f71083 -> weakly_exposed
```

## Must Not

Credit the exact comparison of the sorted result.
