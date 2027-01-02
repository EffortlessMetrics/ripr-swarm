# Fixture: python_uncollected_file_beside_collected_test

Spec: RIPR-SPEC-0238

## Given

`tests/check_typing.py` calls the changed function, but no runner collects a
file of that name. `tests/test_parser.py` is collected, reaches the function
through `parse` and fails on the edit.

## When

`cargo xtask fixtures python_uncollected_file_beside_collected_test`

## Then

The finding reads `static_unknown` from the collected test, which reaches the
function through `parse` only (#21313). It reads the same without
`tests/check_typing.py` (#20646).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:parser.py:python_preview:daf34cad -> static_unknown
```

## Must Not

- Report `test_activation_unresolved` for a file no runner collects while a collected test reaches the change.
- List the test of the uncollected file as related.
