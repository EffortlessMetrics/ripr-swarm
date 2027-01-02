<!-- section: Fixed -->
- Rust: a function passed by its name to a standard method that runs it, such
  as `v.iter().map(price)`, `v.sort_by(by_len)` or `map(Self::price)`, now
  counts as called there. A change in `price` used to read "no static test
  path" although a test ran it (#22144).
