# Fixture: python_store_beside_returned_attribute

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`settle` stores a number into `order.tries` and returns `order.total * 2`. `Order` is a plain dataclass. A test asserts `settle(order) == 8` for `Order(4)`.

## When

The stored number changes from 1 to 2. The result is the same, so the test passes on both versions.

## Then

One `weakly_exposed` finding whose missing check asks for an assertion that reads `order.tries` after the call (#23264).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:app_svc.py:python_preview:bbd854d6 -> weakly_exposed
```

## Must Not

Credit the assertion on the result because the function reads the same object again.
