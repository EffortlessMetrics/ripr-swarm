# Fixture: rust_record_literal_argument_boundary_on_unread_field

Spec: RIPR-SPEC-0001

Owner: analysis-fixtures

Issue: #17961

## Given

`adult` changes `p.age > 18` to `p.age >= 18`. The test calls it with
`&P { age: 40, score: 18 }`. The boundary value `18` sits on `score`, a
field `adult` never reads, and `age` is `40`, so the test passes for either
version.

## When

`cargo xtask fixtures rust_record_literal_argument_boundary_on_unread_field` runs the public diff analyzer.

## Then

The `return_value` finding reads `weakly_exposed`, as the `predicate` finding
already does. The record literal feeds the owner only the
fields it reads (`age = 40`), so the test supplies no boundary input.

```expected-classes
probe:src_lib.rs:predicate:b4ba1947 -> infection_unknown
probe:src_lib.rs:return_value:1fc9e053 -> infection_unknown
```

History-sync join (#17712): the joined tree carries the public activation
rule, which reads the boundary operand `p.age` as unresolved and stops at
`infection_unknown` before it reads the record literal. Neither reading
promotes. The block records the joined reading; the intended reading above
is restored by #17712.

## Must Not

- Credit the literal `18` on `score` as a boundary input to `p.age`.
- Use mutation-runtime outcome vocabulary.
