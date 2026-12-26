<!-- section: Fixed -->
- Rust: a changed return line no longer reads `exposed` when every related test
  expects the constant the replaced line returned, as in
  `assert_eq!(total(&[]), 0)` after `0` became `out`. Those tests pass on both
  versions. ripr names the old constant and asks for an input whose result
  differs from it (#21011).
