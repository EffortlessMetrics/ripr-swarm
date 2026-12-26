<!-- section: Fixed -->
- Rust: a changed line no longer reads `exposed` when every related test passes on both versions, for a method that takes `mut self`, uses a constant of its `impl`, or returns `Err(x.into())` on another branch, and for `try_from`, `flatten` and an edit that only an uneven text shows (#21675).
