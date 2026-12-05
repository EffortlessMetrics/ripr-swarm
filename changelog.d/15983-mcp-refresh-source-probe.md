<!-- section: Fixed -->
- An MCP refresh with an omitted source now reports `in_flight` while it checks
  for tracked edits. A later explicit refresh receives `analysis_in_flight`
  and the first caller keeps its place (#15983).
