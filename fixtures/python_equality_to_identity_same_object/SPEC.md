# Fixture: python_equality_to_identity_same_object

Spec: RIPR-SPEC-0028

## Given

`truncate(level)` returns 1 when `level == "build"` and 2 otherwise. The edit changes `==` to `is`. The test asserts `truncate("build") == 1`.

## When

`cargo xtask fixtures python_equality_to_identity_same_object`

## Then

The finding reads `weakly_exposed`: `==` and `is` differ only for an equal value that is another object, and the test passes the one object Python keeps for the literal `"build"`. It passes on both versions (#20843).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:16653d45 -> weakly_exposed
```

## Must Not

Credit an edit from `==` to `is` as `exposed` when every strong call passes the same object.
