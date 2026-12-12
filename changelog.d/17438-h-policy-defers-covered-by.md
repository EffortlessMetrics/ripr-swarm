<!-- section: Internal / CI -->
- The admission policy preflight defers only the `covered_by` test-binary
  build and listing to the merge-queue run (whose Rust route enumerates in
  full), removing the two nested test builds that took about 12 of a cold H
  job's 20 minutes (#17438). A change set
  that deletes or renames any path now always enumerates, because Rust reads
  documents with `include_str!` and a removed one can break a test build; so
  does a changed file that is not valid UTF-8.
