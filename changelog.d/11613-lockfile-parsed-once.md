<!-- section: Changed -->
- `ripr check` is faster on Rust workspaces with a large `Cargo.lock`: the file is parsed once for a check, not once for every directory and crate it asks about. No finding changes (#11613).
