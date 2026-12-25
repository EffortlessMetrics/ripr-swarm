<!-- section: Changed -->
- An MCP refresh's seam inventory builds its table of test lookups once. The
  repo-wide seam count, the seam walk of the changed files and the evidence
  pass read the same table instead of building it up to twice, with identical
  responses (#20591).
