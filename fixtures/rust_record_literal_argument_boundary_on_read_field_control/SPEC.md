# Fixture: rust_record_literal_argument_boundary_on_read_field_control

Spec: RIPR-SPEC-0001

Owner: analysis-fixtures

Issue: #17961

## Given

`adult` changes `p.age > 18` to `p.age >= 18`. The test calls it with
`&P { age: 18, score: 7 }`, so the field `adult` reads holds the boundary
value and the test fails on the old version.

## When

`cargo xtask fixtures rust_record_literal_argument_boundary_on_read_field_control` runs the public diff analyzer.

## Then

The `return_value` finding keeps `exposed` from the boundary input on the
read field. The `predicate` finding reads `weakly_exposed` here on main
already, for a reason this rule does not own.

```expected-classes
probe:src_lib.rs:predicate:b4ba1947 -> weakly_exposed
probe:src_lib.rs:return_value:1fc9e053 -> exposed
```

## Must Not

- Lose the boundary input that sits on the field the owner reads.
- Use mutation-runtime outcome vocabulary.
