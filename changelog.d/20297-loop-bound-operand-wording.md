<!-- section: Fixed -->
- Rust: when a changed condition compares a value bound by a `for` or
  `while let` loop (`for (idx, line) in .. { if idx > 0 {`), the `unknown`
  reason now names the loop and ends with "run the related tests on the old
  and the new code". It used to suggest adding "a related test that passes
  literal inputs on each side of the boundary", which tests of such code
  often already do. The reading itself is unchanged (#20297).
