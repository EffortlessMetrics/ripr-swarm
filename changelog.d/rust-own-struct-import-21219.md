<!-- section: Fixed -->
- Rust: `E(3).method()` counts as a call of the method when the test module
  imports the tuple struct `E` by a crate path such as `use crate::E;`. (#21219)
