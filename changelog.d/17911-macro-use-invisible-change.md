<!-- section: Fixed -->
- Rust recognizes when a test input gives the same result before and after a
  change in crates that import unrelated macros through an indexed
  `#[macro_use] mod`. A module that may replace an assertion macro still
  prevents that reading (#17911).
