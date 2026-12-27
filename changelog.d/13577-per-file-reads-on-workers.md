<!-- section: Fixed -->
- `ripr check` is faster on a large Rust workspace, with the same findings.
  Renamed imports, doc examples, member manifests, both sides of the changed
  files and the corpus hash of a cached run were read one file after another;
  they are now read on the worker threads (#13577).
