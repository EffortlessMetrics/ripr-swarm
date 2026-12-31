<!-- section: Fixed -->
- Rust: an exact `assert_eq!` on a plain function keeps its credit when the test module has a second glob import, such as `use proptest::prelude::*;` beside `use super::*;` (#21773).
