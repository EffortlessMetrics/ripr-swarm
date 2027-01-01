# Fixture: rust_cross_package_shared_method_other_receiver

Spec: RIPR-SPEC-0407

## Given

The control of `rust_cross_package_shared_method_typed_receiver`: the same
workspace and the same edit to `Meta::discount`, with one thing changed. The
test in `crates/app/tests/it.rs` builds the other type:

```rust
assert_eq!(mk::Flag::new(1).discount(100), 100);
```

It runs `Flag::discount`, never `Meta::discount`, so `cargo test -p app`
passes before and after the edit.

## When

Run `cargo xtask fixtures rust_cross_package_shared_method_other_receiver`.

## Then

The test shares only the method's name with the changed owner. It is not
related to the finding, which reads `no_static_path`.

```expected-classes
probe:crates_mk_src_lib.rs:predicate:73d82e15 -> no_static_path
```

## Must Not

- Relate the test to `Meta::discount` through the shared method name or the
  dependency edge from `app` to `mk`.
- Read the change as noticed or partly noticed.
