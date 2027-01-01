# Fixture: python_store_behind_returned_property_control

Spec: RIPR-SPEC-0238

## Given

`settle` stores a number into `order.fee` and returns `order.total * 2`. `total` is a property that adds `fee`. A test asserts `settle(order) == 12` for `Order(4)`.

## When

The stored number changes from 1 to 2. The result changes from 10 to 12, so the test fails on the old version.

## Then

One `exposed` finding: a property may show the stored attribute (#23264).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:app_svc.py:python_preview:72ea86de -> exposed
```

## Must Not

Withhold credit because `total` is another name than `fee`.
