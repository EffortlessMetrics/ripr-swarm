# Fixture: rust_qualified_constant_owner_receiver

Spec: RIPR-SPEC-0108
Related spec: RIPR-SPEC-0197
Issue: #20766

## Given

The integration test calls `T::read(1)` and discards the answer. Its only
assertion checks `h::FLAG.read(1)`. Here `FLAG` is a constant of type
`T`. A record in `h::other` also has the name `FLAG` and its own `read`.
The test fails before the change from `a > 0` to `a > 1` in `T::read`
and passes afterwards.

## When

```bash
cargo xtask fixtures rust_qualified_constant_owner_receiver
```

## Then

The assertion on the constant checks the exact value of `T::read(1)`.
Keep the strong oracle and direct owner link for `z_owner`.

```expected-classes
probe:src_target.rs:predicate:e5c80c6a -> exposed
```

## Must Not

- Treat the constant as the constructor of the record in another module.
