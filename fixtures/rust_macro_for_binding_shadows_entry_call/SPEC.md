# Fixture: rust_macro_for_binding_shadows_entry_call

Spec: RIPR-SPEC-0108
Related spec: RIPR-SPEC-0001
Issue: #3727

## Given

`scale` changes its predicate from `x > 0` to `x >= 0` and is reached only
through the public `step`. The one test never calls `step`: inside an
`assert!` argument a `for` pattern binds the name `step` to a closure, and the
call runs the closure. A `const` outside the test names the imported `step`
without calling it, so the import is used.

The authored crate compiles, and its one test passes on both the old and the
new tree (`cargo test` on both), so the test cannot tell the two apart.

## When

```bash
cargo xtask fixtures rust_macro_for_binding_shadows_entry_call
```

## Then

The `predicate` finding reads `no_static_path`: the only call spelled `step`
is the loop binding.

## Must Not

- Read the finding as `exposed` or `weakly_exposed` through the local binding.
