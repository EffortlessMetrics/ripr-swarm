<!-- section: Fixed -->
- A Rust test that calls a method on its own file's tuple struct
  (`Wrap(4).doubled()` under `use super::*;`) is no longer read as reaching a
  same-named method on a same-named struct declared in another file. The
  finding reads `reachable_unrevealed` instead of `weakly_exposed` (#18930).
