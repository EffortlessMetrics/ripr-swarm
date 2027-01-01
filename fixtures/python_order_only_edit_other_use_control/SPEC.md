# Fixture: python_order_only_edit_other_use_control

Spec: RIPR-SPEC-0238

## Given

`pending` returns its jobs in order. One test asserts `sorted(pending([2, 1])) == [1, 2]`, another joins the result and fails on the change.

## When

`return sorted(jobs)` becomes `return list(jobs)`.

## Then

One `exposed` finding, as before #23231: one use of the function is no sorting read.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:app_svc.py:python_preview:c2f71083 -> exposed
```

## Must Not

Lower a change that the second test notices.
