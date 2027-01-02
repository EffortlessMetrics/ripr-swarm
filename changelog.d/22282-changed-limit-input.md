<!-- section: Fixed -->
- Rust: `ripr check` prints the stub with the right input when a changed constant
  is the limit of a comparison: for `MAX` from 10 to 11 in `if v >= MAX`, the
  test needs `v` at 10. It printed a stub that left the input open (#22282).
