<!-- section: Fixed -->
- Rust: an assertion inside `for x in 1..36 { .. }` is no longer set aside
  as "inside a `for` loop, which may run zero times". A range written as two
  integer literals that holds at least one value (`a..b` with `a < b`,
  `a..=b` with `a <= b`) runs its body on every run, like a `for` over a
  non-empty array. An empty or reversed range, a bound that is a name or a
  call, and a range adapter such as `.rev()` keep the old reading. The loop
  variable and any `let` in the body are still not read as an expected value,
  and a name bound in such a loop does not count as observing a changed
  expression that happens to spell the same word (#17829).
