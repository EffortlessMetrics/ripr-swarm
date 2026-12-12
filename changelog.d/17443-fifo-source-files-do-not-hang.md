<!-- section: Security -->
- `ripr check` no longer hangs forever on a checkout that holds a FIFO named
  like a Rust source or test file, a member `Cargo.toml` or a
  `.cargo/config.toml`. Working-tree source reads and the Rust manifest and
  Cargo config reads now refuse anything that is not a regular file before
  opening it, the same rule `ripr.toml` and report artifacts already follow
  (#17443).
