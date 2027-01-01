<!-- section: Fixed -->
- Rust: a test at the limit of a method that compares with a named constant
  (`x > Self::LIMIT`, `x > LIMIT`, `x > LIMIT - 2`) is credited like a test of
  a method that compares with a number, also when the test passes the constant
  by name (`limits.over(Limits::LIMIT)`). Such a test read `weakly_exposed`
  with an unpaired boundary call although it fails on the change (#22672).
- Rust: a boundary constant that the changed function imports from another
  module of the same file is read through `use crate::m::LIMIT;`,
  `use super::m::LIMIT;`, a glob of that module, and a `use` in the function's
  body (#22672).
- Rust: when one assertion or one binding calls the methods of two types that
  share a name, only the changed method's calls count.
  `assert_eq!((other.over(10), limits.over(50)), (false, true))` no longer
  credits a change at 10 in `Limits::over` (#22672).
- Rust: a boundary call assigned after its declaration (`let got;`, then
  `got = limits.over(10);`) pairs with the assertion on `got` (#22672).
