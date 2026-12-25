# Fixture: rust_added_guard_same_value

Spec: RIPR-SPEC-0197

## Given

`parse` converts every parse error to `E::Invalid(0)` and gains
`if s == "-1" { return Err(E::Invalid(0)); }` above that conversion (#20263).
`-1` does not parse as `u32`, so the two versions are the same function. Its
test pins `parse("-1")` with `assert_eq!(.., Err(E::Invalid(0)))` and passes
with and without the guard.

## When

`cargo xtask fixtures rust_added_guard_same_value` runs the public analyzer.

## Then

- The added condition reads its `predicate` probe as `weakly_exposed`. The
  discriminate stage names `added_guard_same_value`.

```expected-classes
probe:src_lib.rs:predicate:60c6db39 -> weakly_exposed
```

## Must Not

- Read the same-value guard as `exposed`.
