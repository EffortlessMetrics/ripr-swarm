<!-- section: Fixed -->
- Rust: tests in `lib.rs` earn credit for a function or type brought in with
  `mod enc; pub use enc::f;`. Only the `self::enc::f` and `crate::enc::f`
  spellings did before. (#21161)
