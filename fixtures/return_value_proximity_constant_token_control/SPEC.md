# Fixture: return_value_proximity_constant_token_control

Spec: RIPR-SPEC-0094

Owner: analysis-fixtures

Issue: #18943

## Given

The same crate as `return_value_proximity_constant_token`, except that
`is_at_least_mib_smoke` asserts the owner's result on both sides of the
threshold: `assert!(Size::mib(2).is_at_least_mib())` and
`assert!(!Size(1).is_at_least_mib())`. `mib_constant` is unchanged.

## When

`cargo xtask fixtures return_value_proximity_constant_token_control` runs the public diff analyzer.

## Then

The `return_value` finding reads `exposed`: the test that calls the owner and
asserts on its result keeps its credit. Only proximity-only confirmation is
withheld.

```expected-classes
probe:src_lib.rs:predicate:d3160dcd -> weakly_exposed
probe:src_lib.rs:return_value:3656f499 -> exposed
```

## Must Not

- Withhold the credit of a test that calls the owner and asserts its result.
- Use mutation-runtime outcome vocabulary.
