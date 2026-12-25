<!-- section: Fixed -->
- `ripr check` is faster on the first run in a large Rust workspace. The scan
  for macros that rebind an assertion read a file again for each of about
  thirty macro names; it now reads the file once and answers for all of them.
  No finding changes (#11613).
