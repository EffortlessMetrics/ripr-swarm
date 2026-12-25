<!-- section: Fixed -->
- `ripr check` is much faster on a Rust file with many tests behind a feature
  gate. It read the whole file again for each test to see why its assertions
  were refused; it now reads the file once per run. A one-line edit in rmcp's
  11,316-line `auth.rs` went from 50 seconds to 8. No finding changes
  (#11613).
