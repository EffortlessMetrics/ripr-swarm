<!-- section: Fixed -->
- Rust: a test of `lamp::State` no longer credits a change in `door::State` when it
  calls `State::step(..)` by path, holds the value in a `let mut`, or imports the
  type from the crate root or by a glob (#23219).
- Rust: a test of a constructor or another function without `self`
  (`lamp::State::new`) no longer credits a change in the function of that name on
  the `State` of another file (#23244).
- Rust: a direct trait method call on `lamp::State` no longer credits a change in
  the same trait's `impl` for `door::State` (#23251).
