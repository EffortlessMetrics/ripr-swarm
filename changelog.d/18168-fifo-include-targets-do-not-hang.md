<!-- section: Security -->
- `ripr check` no longer hangs forever on a FIFO named by `include!`,
  `include_str!`, `include_bytes!` or a crate-level
  `#![doc = include_str!(..)]`. Resource identities are hashed by streaming,
  so an `include_bytes!` target is no longer read whole into memory. When the
  nearest member `Cargo.toml` exists but cannot be read, ripr no longer
  borrows a parent manifest's package or dependency table. (#18168)
