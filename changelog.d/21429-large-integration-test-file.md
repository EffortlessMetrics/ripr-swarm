<!-- section: Fixed -->
- Rust: `ripr check` no longer parses a large integration test file again for
  every assertion in it. A one-function change with 2,000 tests in one file took
  133 seconds in a debug build and now takes 12, with the same report (#21429).
