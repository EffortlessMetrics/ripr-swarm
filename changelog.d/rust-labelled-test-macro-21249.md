<!-- section: Fixed -->
- Rust: tests written by a project's own macro with labelled arguments
  (`test!(root, uri = "/", expected = Some(""),)`) are now read, and so are
  macros that take an optional trailing comma. Before, the function they call
  looked untested. (#21249)
