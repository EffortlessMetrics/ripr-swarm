<!-- section: Fixed -->
- A Rust test that passes `&Vec::new()` or `&vec![]` directly to a slice
  parameter is now read as the empty input of an `xs.len()` boundary, so a
  boundary the test already exercises is no longer reported as unresolved.
  Workspaces that declare their own `Vec` name or `vec!` macro keep the earlier
  reading (#6501).
