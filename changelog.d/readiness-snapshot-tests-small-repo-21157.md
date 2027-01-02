<!-- section: Internal / CI -->
- Six readiness-snapshot tests build their snapshots in the small committed
  fixture repository instead of this checkout, where each build hashed every
  tracked file to prove the tree clean. Their assertions are unchanged, one
  build stays in this checkout, and a new test reads this checkout's own
  committed identity (#21157).
