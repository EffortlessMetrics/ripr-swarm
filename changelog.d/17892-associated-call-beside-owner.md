<!-- section: Fixed -->
- A Rust unit test in the usual `mod tests { use super::*; }` module that
  asserts the exact result of an associated function (`assert_eq!(Size::kb(2),
  2048)`, `assert_eq!(Size::kb(2).0, 2048)`) now confirms a changed return
  value, so the finding reads `exposed` instead of `weakly_exposed` and the
  agent loop can close the gap. Before, only a `tests/*.rs` file importing the
  type by crate name got this credit. A test whose `Size` may be another type
  (a local declaration, a rename, another import) keeps `weakly_exposed`
  (#17892).
