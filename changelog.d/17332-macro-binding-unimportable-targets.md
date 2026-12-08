<!-- section: Fixed -->
- Rust: a macro invocation whose arguments mention `assert_eq` (or another
  assertion macro) inside an integration test, bench or example crate, such as
  ripgrep's `rgtest!(.., |dir, cmd| { assert_eq!(..) })` in a `tests/` module,
  no longer stops ripr crediting `assert_eq!` in every other crate's tests.
  No crate can depend on such a target, so its expansion can rebind the macro
  only in that target. A file the library also compiles, and every target
  when manifest authority is unavailable, still refuses (#17332).
