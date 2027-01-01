<!-- section: Fixed -->
- `ripr check` now follows declared Rust modules under source directories
  named `fixtures`, `node_modules`, `examples`, `benches`, `out`, `gen` or
  `generated`. It also reads a declared `target/mod.rs` beside a flat library
  or in a directory shared with Cargo's cache. Previously it could miss a
  changed function or the test that exercises it. Generated files and
  unrelated build output stay outside the analysis. (#23710)
