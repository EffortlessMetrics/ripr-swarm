# Fixture: python_stranger_method_from_a_table

Spec: RIPR-SPEC-0238

## Given

`MissingOption.format_message` now also returns `self.message`. The only test
calls `error.format_message()` and keeps the text in a local named `message`.
Every row of its parametrize table builds `error` from another class,
`shop.FileError(..)`. The package re-exports `FileError` but not the changed
class.

## When

`cargo xtask fixtures python_stranger_method_from_a_table`

## Then

The finding is `weakly_exposed`: no row runs the changed method.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_shop_errors.py:python_preview:v1-96cd62d8 -> weakly_exposed
```

## Must Not

Do not read `exposed` from a word of the changed line when a table only fills
the receiver with objects of another class.
