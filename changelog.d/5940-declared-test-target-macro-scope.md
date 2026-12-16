<!-- section: Fixed -->
- A test-wrapping macro in an integration test crate declared by
  `[[test]] path` (with `autotests = false`, as ripgrep does) no longer
  stops ripr crediting `assert_eq!` in other crates. ripgrep's
  `rgtest!(.., |dir, cmd| { .. assert_eq!(..) .. })` in `tests/feature.rs`
  refused every `assert_eq!` in the workspace; it now stays in that test
  crate, like an automatically discovered test, bench or example (#5940).
