# Fixture: python_fixture_xfail_static_unknown

Spec: RIPR-SPEC-0238

## Given

`price` changes `return n * 3` to `return n * 4`. The only test asserts `price(2) == 6` and requests the fixture `db`, whose body calls `pytest.xfail(...)`. Pytest reports the test xfailed on the old and the new code.

## When

`cargo xtask fixtures python_fixture_xfail_static_unknown`

## Then

The finding is `static_unknown` with `test_activation_unresolved`: an xfail raised by a fixture the test runs under stops the body from running, so it controls the test the way a skip does (rule 24, #18278).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:b54b5c85 -> static_unknown
```

## Must Not

Credit the change as `exposed` through a test whose requested fixture xfails.
