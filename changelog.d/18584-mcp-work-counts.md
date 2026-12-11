<!-- section: Internal / CI -->
- `RIPR_REPO_EXPOSURE_LATENCY_TRACE` now also prints the work-count receipt
  when `ripr mcp --stdio` exits, so a long-lived server reports the work it
  did instead of printing nothing, and the receipt carries the number of
  seams whose evidence was evaluated together with the repository's own seam
  total and whether the default seam cut was lifted for it. A new
  per-change test drives one MCP refresh after one edit in a repository
  inside the widening band and bounds the evaluated seams, so a refresh that
  reruns the evidence pass over the whole repository fails in the same PR
  instead of in a nightly lane (#18584).
