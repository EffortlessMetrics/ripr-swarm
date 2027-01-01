# Fixture: return_value_bound_shared_field_name_control

Spec: RIPR-SPEC-0094

Owner: analysis-fixtures

Issue: #17327

## Given

`Version::next_major` changes its returned tail from `self.major` to
`self.major + 1`. The test binds the owner's value to a local named `major`
and asserts `assert_eq!(major, 2)`, which fails for the old version.

## When

`cargo xtask fixtures return_value_bound_shared_field_name_control` runs the public diff analyzer.

## Then

The `return_value` finding stays `exposed`. The shared token `major` sits in
an operand that carries the owner call's value through a once-bound `let`, so
the #17327 restriction leaves its confirmation in place.

```expected-classes
probe:src_lib.rs:return_value:ebb3a560 -> exposed
```

## Must Not

- Withhold confirmation from an assertion that compares the owner's value.
- Use mutation-runtime outcome vocabulary.
