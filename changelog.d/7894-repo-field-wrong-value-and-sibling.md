<!-- section: Fixed -->
- Rust: in the repo-wide report, a changed struct field no longer reads
  `strongly_gripped` when the test compares the function's result with a value
  the function does not return, or reads the field on another function's result
  (#7894).
