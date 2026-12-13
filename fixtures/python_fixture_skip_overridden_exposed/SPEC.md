# Fixture: python_fixture_skip_overridden_exposed

Spec: RIPR-SPEC-0238

## Given

`price` changes `return n * 3` to `return n * 4`. `tests/conftest.py` defines a fixture `db` that calls `pytest.skip(...)`, but the test module defines its own fixture `db` that returns a value, and the only test requests `db` and asserts `price(2) == 6`. Pytest resolves `db` to the module's nearer definition, so the test passes on the old code and fails on the new code.

## When

`cargo xtask fixtures python_fixture_skip_overridden_exposed`

## Then

The finding stays `exposed`: the skipping conftest fixture is overridden by a nearer fixture of the same name, so it controls nothing (rule 24, #18278).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:b54b5c85 -> exposed
```

## Must Not

Withhold the credit because a skipping fixture of the same name exists in a farther scope.
