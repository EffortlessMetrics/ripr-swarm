<!-- section: Fixed -->
- Rust: a test at the limit of a method that compares with a named constant
  (`x > Self::LIMIT`, `x > LIMIT`, `x > LIMIT - 2`) is credited like a test of
  a method that compares with a number, also when the test passes the constant
  by name (`limits.over(Limits::LIMIT)`). Such a test read `weakly_exposed`
  with an unpaired boundary call although it fails on the change (#22672).
- Rust: a boundary test of another type's method no longer earns credit for a
  changed method of the same name. `other.over(10)` beside
  `limits.over(9)` read as `exposed` for `Limits::over`, although both pass
  before and after the change (#22672).
- Rust: a boundary constant that the changed function imports from another
  module of the same file is read through `use crate::m::LIMIT;`,
  `use super::m::LIMIT;`, a glob of that module, and a `use` in the function's
  body (#22672).
