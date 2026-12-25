<!-- section: Fixed -->
- `ripr check` is faster on a changed Rust file with many `vec!` or `format!`
  calls. Checking whether the file gives such a macro another meaning read
  the whole file once per call; it now reads it once per macro name. No
  finding changes (#11613).
