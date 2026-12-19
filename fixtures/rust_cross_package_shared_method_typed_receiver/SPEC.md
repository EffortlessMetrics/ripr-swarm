# Fixture: rust_cross_package_shared_method_typed_receiver

Spec: RIPR-SPEC-0407

## Given

A two-member workspace. `mk` declares `Meta` and `Flag`, each with its own
`discount`, so the method's name is not unique in the workspace. The edit
changes `Meta::discount` from `price > 100` to `price >= 100`. The only test
is in the other member, `crates/app/tests/it.rs`, where `app` has a
dev-dependency on `mk`:

```rust
assert_eq!(mk::Meta::new(1).discount(100), 100);
```

`cargo test -p app` passes before the edit and fails after it.

## When

Run `cargo xtask fixtures rust_cross_package_shared_method_typed_receiver`.

## Then

The receiver is built by `mk::Meta::new`, so the call is `Meta::discount`
whatever else is named `discount`. The test is related as a direct owner call
and its exact pin on the boundary input reads the change as noticed.

```expected-classes
probe:crates_mk_src_lib.rs:predicate:73d82e15 -> weakly_exposed
```

History-sync join (#17712): the joined tree carries the public
oracle-identity rule, which withholds `exposed` here until the asserted
value's identity is resolved. The block records the joined reading; the
intended reading above is restored by #17712.

## Must Not

- Drop the test from the finding because `Flag::discount` shares the name.
- Claim the test would catch every wrong `Meta::discount`; the reading is
  static evidence for this edit only.
