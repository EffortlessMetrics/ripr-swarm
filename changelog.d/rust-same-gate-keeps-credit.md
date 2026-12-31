<!-- section: Fixed -->
- Rust: a test behind the same feature or platform gate as the changed code
  now gets credit when a plain `cargo test` or a test command in the project's
  workflows, `Makefile`, `justfile` or Cargo aliases switches the gate on. The
  finding names the gate, so you know which feature a test run needs (#22553).
