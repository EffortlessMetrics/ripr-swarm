<!-- section: Fixed -->
- Rust: a test of `lamp::State` no longer credits a change in `door::State` when it
  calls `State::step(..)` by path, or imports the type from the crate root or by a
  glob (#23219).
