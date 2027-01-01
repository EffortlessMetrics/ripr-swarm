<!-- section: Fixed -->
- `ripr check` now reports `weakly_exposed` for a Rust edit from
  `first(x, x * 2)` to `first(x, x * 3)` when `first` simply returns its first
  parameter and a test only checks the result at `x = 4`. The same applies
  to the multiplier in `[x, x * 3][0]` (#23718).
