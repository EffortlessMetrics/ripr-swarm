# Fixture: rust_trait_default_kept_library_alias_path

Spec: RIPR-SPEC-0108
Related spec: RIPR-SPEC-0001
Issue: #17315

## Given

The trait default `Shape::area` changes from `self.base() * 2` to
`self.base() * 2 + 1`. `Square` overrides `area` to return `7`; `Circle`
keeps the default. The integration test in `tests/area.rs` reaches `area`
through a library path that names the type through a module (`al::Circle` is an alias of `Square`; `pre::Circle` re-exports the real `Circle`), and the value it calls is `Circle`, so the call runs the
changed default.

The authored crate compiles. Its one test passes on the new tree and fails
on the old tree (`cargo test` on both), so the test does tell the two apart.

## When

```bash
cargo xtask fixtures rust_trait_default_kept_library_alias_path
```

## Then

Exactly one `return_value` finding is reported, and the related test
`shape_area` is a `direct_owner_call` with an `exact_value`/`strong`
assertion. The finding is not `reachable_unrevealed` or `no_static_path`.

Today the finding reads `weakly_exposed`, because ripr does not confirm that
the literal `7` is the default's value for this receiver. That class is the
current conservative reading, not the contract of this control; the corpus
case pins the relation, not the class.

`rust_trait_default_override_library_alias_path` is the over-credit half: the same receiver
spelling over the overriding `Square` gets no direct owner call.

## Must Not

- Refuse the direct owner call because another impl of `Shape` overrides
  `area`.
- Claim from static evidence that the test catches the change.
