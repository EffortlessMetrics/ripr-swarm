<!-- section: Fixed -->
- Rust: a changed match arm whose result wraps the matched value in an
  operator (`7 => Some(d + 1)`) now reads `exposed` under an exact assertion
  that selects that arm (`assert_eq!(val(7), Some(8))`), the same as the bare
  `7 => d + 1` arm. Before, `Some(d` was taken for a pattern that rebinds
  `d`, and the arm read `weakly_exposed` (#17328).
