<!-- section: Fixed -->
- `ripr check` is faster on large Rust workspaces. Several passes read the
  same files on different threads, and each parsed them again. The threads of
  one run now share those parses, up to a fixed amount of source text. A
  repeat check of zed takes 19 s instead of 24 s. No finding changes (#11613).
