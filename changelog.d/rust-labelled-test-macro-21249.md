<!-- section: Fixed -->
- Rust: tests written by a project's own macro with labelled arguments
  (`test!(root, uri = "/", expected = Some(""),)`) are now read, and so are
  macros that take an optional trailing comma. Before, the function they call
  looked as if no test reached it. (#21249)
- Rust: a file with a thousand such macro calls, labelled or not, is read in
  seconds instead of a minute or more. (#21249)
