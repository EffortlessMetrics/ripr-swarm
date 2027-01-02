<!-- section: Changed -->
- The Rust check for a body-local dependency glob beside a same-named
  file-root function compares function names before file paths, so it no
  longer walks path components for every function of the workspace once
  per related test (#23706).
