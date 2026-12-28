<!-- section: Fixed -->
- Rust, in `ripr check`: when a package's integration tests run its built program, code that no
  test is seen calling now says so and points at the place in `tests/` that
  names the program, instead of advising a new test. RIPR does not follow a
  test into a program it starts. (#21323)
