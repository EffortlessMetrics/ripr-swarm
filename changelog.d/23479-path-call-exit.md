<!-- section: Fixed -->
- Rust: a changed constant (`return 2;` to `return 3;`), or a changed value
  behind an early `return`, is credited to a test that calls the function by its
  path (`mycrate::f(4)`), as it already was for a plain `f(4)` (#23479).
