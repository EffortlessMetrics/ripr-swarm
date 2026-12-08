<!-- section: Internal / CI -->
- The admission policy preflight defers only the `covered_by` test-binary
  build and listing to the merge-queue run (whose Rust route enumerates in
  full),
  cutting the H job from about 19 to about 6 minutes (#17438).
