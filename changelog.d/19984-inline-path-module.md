<!-- section: Fixed -->
- `ripr` resolves a literal `#[path]` inside an inline module below that
  module's directory, as rustc does, and compares resolved targets instead
  of literal text when a block-level loader duplicates an item-level one,
  so tests in a file nothing loads (or that only a block-level loader
  loads) no longer read `exposed` (#19984).
