# Fixture: python_stranger_method_shared_word

Spec: RIPR-SPEC-0238

## Given

`MissingOption.format_message` now also returns `self.message`. The only test
calls `FileError(..).format_message()` and keeps the text in a local named
`message`.

## When

`cargo xtask fixtures python_stranger_method_shared_word`

## Then

The finding is `weakly_exposed`: the test never runs the changed method.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:v1-ed555b31 -> weakly_exposed
```

## Must Not

Do not read `exposed` from the word `message` in a check of another class's
method.
