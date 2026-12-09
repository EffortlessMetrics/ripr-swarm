<!-- section: Fixed -->
- An MCP `ripr_refresh` whose saved source or `HEAD` changed while it ran no
  longer reports `fresh_for_working_tree: true`, and the repair card and
  `ripr_prepare_repair` for its items refuse with `stale_snapshot` and a
  `ripr_refresh` recovery instead of routing to a CLI packet placeholder or
  saying a refresh would change nothing (#17764).
