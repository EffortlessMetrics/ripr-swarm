<!-- section: Fixed -->
- Rust match-arm selection no longer reads a bare test input as an enum
  variant when the module that the test's `use super::*` names imports a
  constant of that name (`use consts::Beta;` in `src/lib.rs`, tests in
  `src/tests.rs`), declares one, or globs a constants module, and no longer
  counts a variant glob in a sibling module as importing the input as a
  variant. The changed arm then reads below `exposed` (#19659).
