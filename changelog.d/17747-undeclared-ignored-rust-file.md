<!-- section: Fixed -->
- `ripr check` no longer tells you to `git add -f` a gitignored Rust file that
  no module declares (an ignored `src/gen.rs` with no `mod gen;` in the crate
  root beside it). Such a file is not part of the crate. Declared modules,
  files named by `#[path]` or `include!`, and files ripr cannot place stay in
  the gitignored-files note (#17747).
