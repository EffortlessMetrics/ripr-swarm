<!-- section: Fixed -->
- `ripr check` is no longer slow on one long Rust test whose assertions sit
  inside a `for` loop over a number range, an `if` or a closure, or under many
  nested blocks (#11738).
