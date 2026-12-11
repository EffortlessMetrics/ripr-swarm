# Fixture: associated_call_beside_owner_std_import_control

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #17892

## Given

The crate's own `Duration::from_secs` changes its returned tail from
`n * 1000` to `n * 1024`. The test module imports the standard library's
`std::time::Duration`, calls the crate's function once through `crate::` and
drops the value, then asserts
`assert_eq!(Duration::from_secs(2), Duration::new(2, 0))`. That assertion
compares two standard-library values and passes for either version.

## When

`cargo xtask fixtures associated_call_beside_owner_std_import_control` runs the public diff analyzer.

## Then

The `return_value` finding is not `exposed`. The test's module binds
`Duration` with an explicit `use` that is not the parent module's type, so
the bare `Duration::from_secs(..)` is not read as the owner.

```expected-classes
probe:src_lib.rs:return_value:f52c260a -> weakly_exposed
```

## Must Not

- Credit an associated call whose type name the test's module imports from
  somewhere other than the declaring module.
- Use mutation-runtime outcome vocabulary.
