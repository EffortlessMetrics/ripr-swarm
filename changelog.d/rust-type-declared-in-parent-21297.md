<!-- section: Fixed -->
- Rust: a unit test that calls `Type::method(..)` is seen calling it when
  `src/lib.rs` declares `Type` and the methods and their tests sit in another
  file. (#21297)
