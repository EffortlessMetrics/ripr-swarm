# Fixture: rust_trait_impl_function_local_alias

Spec: RIPR-SPEC-0108
Issue: #15956

## Given

The production `impl Shape for Square { fn area(&self) }` changes from
`self.side * self.side` to `self.side + self.side`. The body of
`pub fn install()` declares `type Tile = Square;` and
`impl Tile { pub fn area(self) -> u32 { 9 } }`, which is an inherent method on
`Square` everywhere. A module `unrelated` declares its own `struct Tile`. The
test `square_area` pins `Square::with_side(3).area()` to `9`.

## When

```bash
cargo xtask fixtures rust_trait_impl_function_local_alias
```

## Then

Exactly one `return_value` finding is not promoted. The related test's
relation is `weak_token_substring`, not `direct_owner_call`: an alias declared
in a function body may name the receiver type, so the inherent `area` written
under it may take the call, and here it does.

The authored crate compiles and its one test passes on both sides of the
diff, because the owned receiver runs the inherent `area(self)`.

## Must Not

- Claim the test reaches the changed trait impl method.
- Read `Tile` as another type because a module declares a `struct Tile`.
