# Fixture: rust_trait_impl_same_name_std_trait

Spec: RIPR-SPEC-0108
Issue: #15956

## Given

The workspace declares its own `trait Into { fn into(&self) -> usize; }` and
the production `impl Into for Shelf { fn into(&self) }` changes from
`self.left * 2` to `self.left + 1`. The test module imports
`std::convert::Into as StdInto`, and `shelf_into` binds
`let shelf: Shelf = Shelf::stocked(3).into();` and pins `shelf.left()` to `3`.

## When

```bash
cargo xtask fixtures rust_trait_impl_same_name_std_trait
```

## Then

Exactly one `return_value` finding is not promoted. The related test's
relation is `weak_token_substring`, not `direct_owner_call`: a standard trait
declares a method named `into`, and the owner's trait sharing that trait's
name does not establish that the owner is the standard one.

The authored crate compiles and its one test passes on both sides of the
diff, because the owned receiver runs the standard `Into::into(self)`.

## Must Not

- Claim the test reaches the changed trait impl method.
- Exempt the owner's trait from the standard-name refusal because its last
  path segment is `Into`.
