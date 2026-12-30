<!-- section: Fixed -->
- Rust: a call added inside a `let` that only sets a limit no longer reads
  `exposed` because some test compares a whole struct. For example,
  `.saturating_mul(64)` in `let max = v.len()..;`, read only by
  `if n > max`, reads `weakly_exposed` when the related tests give the same
  values without the call. A call whose value reaches the compared struct
  keeps `exposed` (#21263).
