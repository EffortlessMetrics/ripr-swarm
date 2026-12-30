<!-- section: Fixed -->
- `ripr check` is no longer slow on one long Rust test whose assertions sit
  inside a `for` loop over a number range, an `if` or a closure, or under many
  nested blocks (#11738).
- `ripr check` is no longer slow on a long Python test that assigns the same
  name again and again, such as `got = f(1)`, `assert got == 1`, `got = f(2)`
  (#11738).
