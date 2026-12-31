<!-- section: Changed -->
- `ripr lsp` keeps two per-file readings of the Rust test-style pass in
  memory between saves (the name scopes around each test of a file that
  renames an import, and a file's `use .. as test` import), each reused only
  for byte-identical file text, so a save no longer parses every such
  unchanged file again in both of its index builds (#13754).
