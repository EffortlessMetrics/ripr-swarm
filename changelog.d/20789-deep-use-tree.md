<!-- section: Fixed -->
- `ripr check` no longer aborts with a stack overflow when a Rust test file
  holds a deeply nested `use` tree; it reports the nesting limit for that
  file and finishes (#20789).
