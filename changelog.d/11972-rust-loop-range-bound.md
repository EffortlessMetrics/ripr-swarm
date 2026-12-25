<!-- section: Added -->
- Rust: `ripr check` now reads a changed range bound in a `for` header of a
  loop that adds up a result (`for i in 1..=n` edited to `1..n`). An exact
  check at an input where the two ranges give different totals, such as
  `assert_eq!(total(4), 10)`, reads as noticed; an input where they agree,
  such as `total(0)`, does not (#11972).
