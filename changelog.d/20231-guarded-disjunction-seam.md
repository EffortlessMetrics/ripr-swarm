<!-- section: Fixed -->
- Rust: `ripr repair` and the repo views no longer say the tests notice a
  boundary inside a `||` condition when another operand decides every
  boundary call (`if member || price >= 100` tested only with
  `cut(100, true)`), so they agree with `ripr check` (#20231).
