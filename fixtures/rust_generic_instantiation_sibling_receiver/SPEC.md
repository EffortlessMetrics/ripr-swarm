# Fixture: rust_generic_instantiation_sibling_receiver

Spec: RIPR-SPEC-0001

Issue: #17959

## Given

`impl Conn<Open>` and `impl Conn<Closed>` each define `cost`. The edit turns
`n > 100` into `n >= 100` in the `Conn<Open>` method. The only test builds
`Conn { state: Closed, sent: 0 }` and asserts `c.cost(100) == 1`, so it calls
the `Conn<Closed>` method.

Executed separately with `cargo test` (not a claim of this analysis): the
test passes on the tree before the edit and on the tree after it.

## When

Run `cargo xtask fixtures rust_generic_instantiation_sibling_receiver`.

## Then

The receiver is not written as the owner's instantiation, so the test is
related by name only. The single predicate finding reads
`reachable_unrevealed`.

```expected-classes
probe:src_lib.rs:predicate:1726bf3c -> reachable_unrevealed
```

## Must Not

- Credit a call on `Conn<Closed>` to the changed `Conn<Open>` method because
  both share the type name `Conn`.
