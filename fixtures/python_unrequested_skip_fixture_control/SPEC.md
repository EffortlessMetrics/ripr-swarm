# Fixture: python_unrequested_skip_fixture_control

Spec: RIPR-SPEC-0238

## Given

`price` changes `return n * 3` to `return n * 4`. The test file defines a fixture `db` that calls `pytest.skip(...)`, but the only test does not request it and asserts `price(2) == 6`. The test passes on the old code and fails on the new code.

## When

`cargo xtask fixtures python_unrequested_skip_fixture_control`

## Then

The finding stays `exposed`: a skipping fixture the test does not run under controls nothing (rule 24, #17964).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:b54b5c85 -> exposed
```

## Must Not

Withhold the credit because a skipping fixture exists somewhere in the file.
