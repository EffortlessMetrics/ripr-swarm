# Fixture: python_twin_class_private_method

Spec: RIPR-SPEC-0201

## Given

`Client.__init__` calls the changed method `self._init_target`. `AsyncClient`,
in the same file, has a method of that name, but both classes derive only from
`BaseClient`. The test builds a `Client`.

## When

`cargo xtask fixtures python_twin_class_private_method`

## Then

`test_connects_directly_by_default` is listed as a test that may reach
`Client._init_target`, so the finding is `weakly_exposed`, not `no_static_path`
(#21250).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:pkg_client.py:python_preview:497b66e4 -> weakly_exposed
```

## Must Not

- Treat a method of an unrelated class as an override of the changed one.
- Credit the test's assertion for the changed method: the relation is reach
  only.
