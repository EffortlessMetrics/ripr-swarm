<!-- section: Fixed -->
- Rust: the repo view that `ripr repair` and `ripr pilot` read no longer calls
  the value after an early-return guard `strongly_gripped` when the only
  test takes the return through the package's own path (`app::cut(100)`).
  It reads `activation_unknown`, as it already did for a bare `cut(100)`,
  and a value in an `if` block that no such call enters now names that
  block instead of reading `weakly_gripped`. A call that reaches the value
  keeps `strongly_gripped` (#22622).
