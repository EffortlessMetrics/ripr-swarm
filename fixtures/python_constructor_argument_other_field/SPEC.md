# Fixture: python_constructor_argument_other_field

Spec: RIPR-SPEC-0238

## Given

Issue #21283. `make_context` builds a `Context` and then sets its `check_name`. The change
passes another role to the constructor. The only test reads
`check_name` and passes on both versions.

## When

`cargo xtask fixtures python_constructor_argument_other_field`

## Then

The finding is `weakly_exposed`: a later line sets the field the test reads.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_context.py:python_preview:37aa0430 -> weakly_exposed
```

## Must Not

- Read `exposed` because the test reads a field of the object the line builds.
