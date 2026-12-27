<!-- section: Fixed -->
- `ripr check` is faster on the first run in a large Rust or TypeScript
  repository. Changed Rust files are read on all cores, the scan for macros
  that rebind an assertion
  reads a file once instead of once per macro name, and a method defined on
  many types no longer searches every file once per type. A large
  TypeScript file is
  scanned for written names once instead of once per method. No finding
  changes (#11613).
