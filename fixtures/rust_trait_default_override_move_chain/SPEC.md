# Fixture: rust_trait_default_override_move_chain

Spec: RIPR-SPEC-0108
Related spec: RIPR-SPEC-0001
Issue: #15752

## Given

The trait default `Shape::area` changes from `self.base() * 2` to
`self.base() * 2 + 1`. `Square` overrides `area` to return `7`; `Circle`
keeps the default. The integration test in `tests/area.rs` reaches `area`
through a six-hop move chain of a boxed value (`let b = a;` through `let g = f;`), and the value it calls is the overriding `Square`.

The authored crate compiles, and its one test passes on both sides of the
diff (`cargo test` on the old and the new tree), because the call runs the
override and never the changed default.

## When

```bash
cargo xtask fixtures rust_trait_default_override_move_chain
```

## Then

Exactly one `return_value` finding reads `reachable_unrevealed`. The related
test `shape_area` keeps its `exact_value`/`strong` assertion, but its
relation is `weak_token_substring`, not `direct_owner_call`.

```expected-classes
probe:src_lib.rs:return_value:a6db0abe -> reachable_unrevealed
```

`rust_trait_default_kept_move_chain` is the control: a three-hop chain over
`Circle`, which keeps the default, keeps its direct owner call.

## Must Not

- Credit the changed default as directly called because the receiver
  spelling hides that its value is the overriding `Square`.
- Read `exposed` or `weakly_exposed` from a test that cannot run the default.
- Infer runtime behavior beyond the static dispatch reading.
