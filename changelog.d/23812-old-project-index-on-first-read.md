<!-- section: Changed -->
- `ripr check` builds its index of the Rust project as it was before the
  diff only when a finding's question reads it, instead of for every diff
  that changes an import or a module line. Most such runs never read it, so
  they no longer hold a second whole-workspace index during classification
  (2.1 GB instead of 3.0 GB resident, 160 s into a check of a 5,000-file
  workspace). Results are unchanged. The
  `RIPR_REPO_EXPOSURE_LATENCY_TRACE` output has a new `old_project_index`
  phase that says whether the index was wanted and whether it was built
  (#23812).
