<!-- section: Fixed -->
- MCP: when the seam inventory refuses because a saved Rust source file changed
  while it was being read, `ripr_refresh` now reports `fresh_for_working_tree:
  false` and `ripr_get_gap` refuses with `stale_snapshot`, matching other
  mid-refresh source moves (#21862).