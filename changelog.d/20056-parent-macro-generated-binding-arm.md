<!-- section: Fixed -->
- Rust match-arm selection no longer reads a bare test input as an enum
  variant when the module that the test's `use super::*` names defines
  a `macro_rules!` item and invokes that same macro at module level, since
  the invocation may generate a constant of that name or the import of one
  (`macro_rules! d { () => { const Beta: Kind = Kind::Alpha; } } d!();` in
  `src/a.rs`, tests in `src/a/tests.rs`). A macro that is only defined, or
  a different macro invoked instead, keeps the earlier reading. The changed
  arm then reads below `exposed` (#20056).
