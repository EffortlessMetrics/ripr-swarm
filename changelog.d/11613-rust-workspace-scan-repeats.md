<!-- section: Fixed -->
- `ripr check` is faster on large Rust workspaces. Reading which modules each
  file declares parsed every file in turn on each run; it now uses the scans
  kept in the cache, on all cores. The scan for macros that rebind an
  assertion reads a file without such macros once instead of once per macro
  name. No finding changes (#11613).
