# Fixture: python_non_skip_mark_alias_control

Spec: RIPR-SPEC-0238

## Given

`price` changes `return n * 3` to `return n * 4`. The only test asserts `price(2) == 6` under `@slow`, a module-level name bound to `pytest.mark.slow`. The test runs and fails on the new code.

## When

`cargo xtask fixtures python_non_skip_mark_alias_control`

## Then

The finding stays `exposed`: a name bound to a mark that is not a skip, skipif or xfail controls nothing (rule 24, #17963). This is the control for `python_skip_mark_alias_static_unknown`.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:b54b5c85 -> exposed
```

## Must Not

Withdraw credit because the test carries a mark spelled through a name.
