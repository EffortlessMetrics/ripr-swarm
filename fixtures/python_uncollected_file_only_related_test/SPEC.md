# Fixture: python_uncollected_file_only_related_test

Spec: RIPR-SPEC-0238

## Given

Only `tests/check_typing.py` relates to the changed function, and no runner
selects that file by its name.

## When

`cargo xtask fixtures python_uncollected_file_only_related_test`

## Then

The finding keeps `test_activation_unresolved` and names the collection
control: the file may still run under a rule ripr does not read (#20122,
#20646).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:parser.py:python_preview:daf34cad -> static_unknown
```

## Must Not

- Read `no_static_path`, which would claim that no test reaches the change.
