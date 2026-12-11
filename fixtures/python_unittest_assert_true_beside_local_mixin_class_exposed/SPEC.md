# Fixture: python_unittest_assert_true_beside_local_mixin_class_exposed

Spec: RIPR-SPEC-0108
Related spec: RIPR-SPEC-0028
Issue: #17331

## Given

`is_bulk` in `app/orders.py` changes from `quantity > 10` to
`quantity >= 10`. The test file holds two classes. `NotesTests` extends a
local mixin and `unittest.TestCase`. `IsBulkTests` extends only
`unittest.TestCase` and asserts `self.assertTrue(is_bulk(10))`, the one
input the two versions disagree on.

The test fails on the old tree and passes on the new tree
(`python -m unittest`), so it does tell the two apart.

## When

```bash
cargo xtask fixtures python_unittest_assert_true_beside_local_mixin_class_exposed
```

## Then

The `predicate` finding reads `exposed`, with `test_is_bulk` as a related
test carrying an `exact_value`/`strong` assertion. `IsBulkTests` is judged
by its own bases, where `assertTrue` is the stock unittest method.

`python_unittest_assert_true_overridden_in_class_weak` is the other half of the pair.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:app_orders.py:python_preview:fa4bc956 -> exposed
```

## Must Not

- Lower `IsBulkTests`'s `assertTrue` to a smoke check because another
  class in the file has a local mixin base.
- Claim from static evidence that the test catches the change.
