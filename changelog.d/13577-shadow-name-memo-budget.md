<!-- section: Changed -->
- The per-worker test-file name memo no longer keeps a source larger than its
  32 MiB key budget, and the rebound-integer memo keeps one entry per owner
  body when workers miss concurrently (#13577).
