<!-- section: Fixed -->
- Running `ripr check` again after an edit in a large Rust workspace no longer
  parses the unchanged files that may rebind an assertion or exiting macro,
  or that declare modules. Their scans are stored with the cache and reused.
  No finding changes (#11613).
