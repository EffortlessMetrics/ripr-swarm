<!-- section: Fixed -->
- `ripr check` now reads the Rust files its discovery skips, such as
  `src/generated.rs`, `src/fixtures/mod.rs` or a file headed
  `// @generated`, before it says a function is "unreferenced in workspace"
  or offers a repair start on that ground: a skipped file that names the
  function withholds both (#20863).
