<!-- section: Changed -->
- `ripr lsp` keeps seven more per-file readings between saves, each reused
  only for byte-identical file text: a file's module declarations and
  gates, its `#[path]` and `include!` flags, its `#[path]` targets, its
  same-file test macro expansions, its empty catch-all macro names, and
  whether a withheld file parses. A save no longer parses every unchanged
  file again for them (#13754).
