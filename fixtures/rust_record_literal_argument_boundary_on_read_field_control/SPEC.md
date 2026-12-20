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

Both findings read `exposed`. The `return_value` finding keeps `exposed`
from the boundary input on the read field. Since #16114 it pairs like its
`predicate` twin, and same-test pairing reads the record literal's own `age`
initializer as the boundary call's input, so the `predicate` finding (weakly
exposed before #16114, from that pairing gap) now reads `exposed` as well.

```expected-classes
probe:src_lib.rs:predicate:b4ba1947 -> exposed
probe:src_lib.rs:return_value:1fc9e053 -> exposed
```

## Must Not

- Lose the boundary input that sits on the field the owner reads.
- Use mutation-runtime outcome vocabulary.
