<!-- section: Fixed -->
- Rust: a test of `lamp::State` no longer credits a change in `door::State` when it
  calls `State::step(..)` by path, holds the value in a `let mut`, or imports the
  type from the crate root or by a glob (#23219).
