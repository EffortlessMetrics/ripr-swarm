<!-- section: Fixed -->
- `ripr check` is faster on large Rust workspaces. The scan for macros that
  rebind an assertion reads a file without such macros once instead of once
  per macro name. No finding changes (#11613).
