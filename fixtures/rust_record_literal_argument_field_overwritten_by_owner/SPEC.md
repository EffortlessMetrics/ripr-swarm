# Fixture: rust_record_literal_argument_field_overwritten_by_owner

Spec: RIPR-SPEC-0186

Owner: analysis-fixtures

Issue: #16114

## Given

`adult` overwrites `p.age = 30` and then, on the same line, changes `p.age > 18` to
`p.age >= 18`. The test calls it with `&mut P { age: 18, score: 7 }`, but
the owner never compares the literal's `age`: both versions return `true`,
so the test passes on either.

## When

`cargo xtask fixtures rust_record_literal_argument_field_overwritten_by_owner` runs the public diff analyzer.

## Then

Neither finding reads `exposed`. A field the owner writes (or lends
`&mut`) does not carry the record literal's initializer, so the literal is
no boundary input and the whole-return pin pairs with nothing.

```expected-classes
probe:src_lib.rs:predicate:b4ba1947 -> weakly_exposed
probe:src_lib.rs:return_value:1fc9e053 -> weakly_exposed
```

## Must Not

- Read the overwritten field's literal initializer as the owner's input.
- Use mutation-runtime outcome vocabulary.
