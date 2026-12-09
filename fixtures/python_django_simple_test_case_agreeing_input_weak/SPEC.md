# Fixture: python_django_simple_test_case_agreeing_input_weak

Spec: RIPR-SPEC-0108
Related spec: RIPR-SPEC-0028
Issue: #17441

## Given

`is_bulk` in `app/orders.py` changes from `quantity > 10` to
`quantity >= 10`. The only test is a method of a class that extends Django's
`SimpleTestCase` and asserts
`self.assertEqual(is_bulk(50), True)`: both versions return `True` for `50`.

The test passes on both sides of the diff (run with Django 6.1 and
`settings.configure()`), so it cannot tell the two apart.

## When

```bash
cargo xtask fixtures python_django_simple_test_case_agreeing_input_weak
```

## Then

The `predicate` finding reads `weakly_exposed`: the test is collected and
reaches `is_bulk`, but its input does not sit on the changed boundary.

`python_django_simple_test_case_boundary_input_exposed` is the other half of the pair.

## Must Not

- Read `exposed` from an exact assertion whose input both versions answer
  the same way.
- Read `no_static_path` because the test class extends `SimpleTestCase`.
