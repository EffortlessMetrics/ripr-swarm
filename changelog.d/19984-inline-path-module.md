<!-- section: Fixed -->
- `ripr` no longer keeps a test file from the unreached-file walk merely
  because some file declares a module of the same name or spells the same
  `.rs` stem: the spare compares the exact file each loaded file's module
  edges resolve to, an item-level `#[path]` inside an inline module now
  resolves below the directory those modules own, and block-level
  `#[path]` spellings are compared after lexical normalization, so tests
  in a file nothing loads no longer read `exposed` (#19984).
