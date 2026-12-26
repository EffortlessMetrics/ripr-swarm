# Fixture: python_constructor_argument_own_field

Spec: RIPR-SPEC-0238

## Given

Issue #21283. `make_context` builds a `Context` and then sets its `check_name`. The change
passes another role to the constructor. The test compares
`role` with the new value and fails on the old version.

## When

`cargo xtask fixtures python_constructor_argument_own_field`

## Then

The finding is `exposed`.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_context.py:python_preview:37aa0430 -> exposed
```

## Must Not

- Read `weakly_exposed` because a later line sets another field.
