# Fixture: rust_predicate_owner_value_masked_clone_from

Spec: RIPR-SPEC-0094

Owner: analysis-fixtures

Issue: #20121

## Given

A predicate that is the owner's returned tail changes from `qty > 10` to
`qty >= 10`. The one test binds `let mut got = over(10)`, overwrites it with
`got.clone_from(&true)`, then asserts `got == true`, which passes for either
version.

## When

`cargo xtask fixtures rust_predicate_owner_value_masked_clone_from` runs the public diff analyzer.

## Then

The predicate finding reads `weakly_exposed`: the compared value no longer
carries the call's result, because an implicit mutable-receiver write
replaced it before the assertion (#20121).

```expected-classes
probe:src_lib.rs:predicate:63b83c61 -> weakly_exposed
probe:src_lib.rs:return_value:23a22a72 -> weakly_exposed
```

## Must Not

- Read `exposed` from an assertion whose compared local was overwritten
  through a method call before the assertion.
- Claim a runtime mutation outcome; this is static evidence only.
