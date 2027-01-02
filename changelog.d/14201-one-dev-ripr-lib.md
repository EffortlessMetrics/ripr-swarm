<!-- section: Internal / CI -->
- `cargo run -p ripr` and `cargo build -p ripr` now reuse the `ripr` library
  that `cargo build -p xtask` built, instead of compiling it a second time.
  Local `cargo xtask precommit` after a `ripr` edit no longer recompiles
  the library for its capability-list and user-text steps (#14201).
