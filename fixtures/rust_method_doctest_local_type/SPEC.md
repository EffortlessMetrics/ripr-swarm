# Fixture: rust_method_doctest_local_type

Spec: RIPR-SPEC-0279

Owner: analysis-fixtures

Issue: #17427

## Given

The inherent method `Meters::doubled` changes `self.0 * 2` to `self.0 * 3`.
Its doc example declares its own `struct Meters(u32);` with its own
`fn doubled`, binds `let m = Meters(2);` and asserts
`assert_eq!(m.doubled(), 4);`. A doc example compiles as a separate crate, so
it runs its own type's method and never the library's.

## When

`cargo xtask fixtures rust_method_doctest_local_type` runs the public diff
analyzer.

## Then

The doc example does not relate to the library's `Meters::doubled`: a method
call on a value of the example's own same-named type is not the library
method's call.

## Must Not

- Credit the library's changed method to a doc example that declares its own
  type of the same name.
