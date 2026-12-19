<!-- section: Internal / CI -->
- The `ripr_work_counts` trace line now also reports `evidence_seams_evaluated`,
  the seams handed to test-grip evidence passes, and
  `compact_evidence_seams_evaluated`, the seams the compact path classifies.
  A new per-change test, `mcp_refresh_work_budget`, bounds them for an MCP `ripr_refresh` after one edit
  in a repository inside the seam-cut widen band, so a refresh that classifies
  the whole repository again (the pre-#17051 rerun) fails in the same PR
  instead of in a consumer's 170-second refresh (#18584).
