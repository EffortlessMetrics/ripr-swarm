# Fixture: python_fixture_skip_in_region_static_unknown

Spec: RIPR-SPEC-0238

## Given

`price` changes `return n * 3` to `return n * 4`. The only test asserts
`price(2) == 6` and requests the fixture `db`, which calls `pytest.skip(...)`
inside a `with contextlib.nullcontext():` and a `try` with only a `finally`.
Neither can swallow the skip, so pytest reports the test skipped on the old
and the new code.

## When

`cargo xtask fixtures python_fixture_skip_in_region_static_unknown`

## Then

The finding is `static_unknown` with `test_activation_unresolved`, the same as
for a skip written as a plain statement of the fixture (rule 24, #21610).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:b54b5c85 -> static_unknown
```

## Must Not

Credit the change as `exposed` through a test whose requested fixture always
skips it, however the call is nested.
