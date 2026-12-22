<!-- section: Fixed -->
- Rust match-arm selection reads each file that declares test modules once
  per changed arm instead of once per mounted test file, so a crate with
  hundreds of `use super::*` test files no longer pays for the parent-module
  check on each of them. A tests module's `#[path]` is read from the
  attribute itself (a doc comment that mentions one is ignored), a renamed
  file (`#[path = "tz.rs"] mod tests;`) and `mod r#tests;` inside an inline
  module are found, an inline module's own `#[path]` is followed the way
  rustc resolves it, and a parent-bound constant there no longer reads as the
  variant (#20074).
