<!-- section: Fixed -->
- Rust: a changed helper that a function calls through its module
  (`helper::discount(n)`) no longer reads `no_static_path` when that function
  is tested from its own file by a `mod tests` with `use super::*;`, or by a
  test that calls `super::price(50)` without an import. A glob or import in
  the function's own module still withholds the link (#21087).
