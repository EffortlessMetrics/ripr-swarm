<!-- section: Fixed -->
- Rust: opaque-parameter helper lending (#9478) no longer copies an assertion
  that reads a helper parameter whose type carries interior mutability behind a
  shared borrow, or a module-visible `static` store the opaque call may have
  written (#18658).