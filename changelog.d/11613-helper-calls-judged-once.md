<!-- section: Changed -->
- `ripr check` is faster on Rust workspaces with long test helpers: each call in a helper is judged once, not once for every other call. No finding changes (#11613).
