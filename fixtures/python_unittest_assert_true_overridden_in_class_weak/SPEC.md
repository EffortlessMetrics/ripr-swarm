# Fixture: python_unittest_assert_true_overridden_in_class_weak

Spec: RIPR-SPEC-0108
Related spec: RIPR-SPEC-0028
Issue: #17331

## Given

`is_bulk` in `app/orders.py` changes from `quantity > 10` to
`quantity >= 10`. `IsBulkTests` extends `unittest.TestCase` but defines its
own `assertTrue` that returns `None` without checking anything, and its
test calls `self.assertTrue(is_bulk(10))`.

The test passes on both sides of the diff (`python -m unittest`): the
overridden `assertTrue` never fails.

## When

```bash
cargo xtask fixtures python_unittest_assert_true_overridden_in_class_weak
```

## Then

The `predicate` finding reads `weakly_exposed`, and the related test's
assertion is `smoke_only`/`smoke`. The receiver's `assertTrue` is not the
stock unittest method.

`python_unittest_assert_true_beside_local_mixin_class_exposed` is the other half of the pair.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:app_orders.py:python_preview:fa4bc956 -> weakly_exposed
```

## Must Not

- Read `exposed` from an `assertTrue` the test class itself replaces.
- Advise an input change when the input already sits on the boundary.
