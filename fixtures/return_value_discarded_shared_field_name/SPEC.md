# Fixture: return_value_discarded_shared_field_name

Spec: RIPR-SPEC-0094

Owner: analysis-fixtures

Issue: #17327

## Given

`Version::is_stable` changes its returned tail from `self.major >= 1` to
`self.major >= 1 && self.pre.is_empty()`. Both tests call the owner directly
and discard its value with `let _ = v.is_stable();`. One then asserts
`assert_eq!(v.major, 1)`, a field of the receiver the test built; the other
asserts on a local it named `major`. Each assertion shares the token `major`
with the changed expression and nothing else: neither compares the owner's
returned value, so both pass for either version of `is_stable`.

Reproduced on dtolnay/semver by the 0.11 pre-release audit (#2379), where the
shared name made the `return_value` finding `exposed` and the agent format
report `verify=complete_with_limits`.

## When

`cargo xtask fixtures return_value_discarded_shared_field_name` runs the public diff analyzer.

## Then

The `return_value` finding reads `weakly_exposed`; the predicate finding for
the new `self.pre.is_empty()` operand is unchanged. A test that calls the
owner directly confirms a value probe through a shared name only when the
assertion's compared operands name the owner or a local that may hold its
value; `v` was built without the owner and `let _` binds nothing.

```expected-classes
probe:src_lib.rs:predicate:58cd1a88 -> propagation_unknown
probe:src_lib.rs:return_value:7b521813 -> weakly_exposed
```

## Must Not

- Credit a shared identifier as observing a value the test discarded.
- Use mutation-runtime outcome vocabulary.
