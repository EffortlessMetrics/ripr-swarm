# Fixture: python_django_simple_test_case_boundary_input_exposed

Spec: RIPR-SPEC-0108
Related spec: RIPR-SPEC-0028
Issue: #17441

## Given

`is_bulk` in `app/orders.py` changes from `quantity > 10` to
`quantity >= 10`. The only test is a method of a class that extends Django's
`SimpleTestCase` and asserts
`self.assertEqual(is_bulk(10), True)`: `10` is the one input the two versions disagree on.

The test fails on the old tree and passes on the new tree (run with Django
6.1 and `settings.configure()`), so it does tell the two apart.

## When

```bash
cargo xtask fixtures python_django_simple_test_case_boundary_input_exposed
```

## Then

The `predicate` finding reads `exposed`, with `test_is_bulk` as a related
test carrying an `exact_value`/`strong` assertion.

`python_django_simple_test_case_agreeing_input_weak` is the other half of the pair.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:app_orders.py:python_preview:fa4bc956 -> exposed
```

## Must Not

- Read `no_static_path` because the test class extends Django's
  `SimpleTestCase` instead of `unittest.TestCase`.
- Claim from static evidence that the test catches the change.
