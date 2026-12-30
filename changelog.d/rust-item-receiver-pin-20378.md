<!-- section: Fixed -->
- Rust: a test that calls a method on a `const` or `static` from its own file
  (`CROCKFORD.encode(4)`, `super::CROCKFORD.encode(4)`) now counts as calling
  that method, and an exact check of the result can read `exposed`. Before, the
  test read as never calling it. A constant whose fields give the same result
  before and after the change gets no credit. (#20378)
