# Fixture: python_patched_argv_fixture_control

Spec: RIPR-SPEC-0238

## Given

An autouse fixture in `conftest.py` replaces `sys.argv` with a list. The
edit changes the factor in `price`, which does not read `sys.argv`, and the
test compares `price(3)` with its new value.

## When

`cargo xtask fixtures python_patched_argv_fixture_control`

## Then

The finding reads `exposed`, as it does without the fixture: the patch
replaces a value of the standard library and no code (#20583).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_calc.py:python_preview:d478aab2 -> exposed
```

## Must Not

- Report `mocked_module` for a patch that substitutes no code and that the changed owner does not read.
