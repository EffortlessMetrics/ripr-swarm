<!-- section: Changed -->
- `ripr lsp` reuses a test file's assertion reading between saves while its
  text and its package's default features are unchanged, so classifying a
  saved change in a large Rust workspace reads fewer unchanged files again
  (#13754).
