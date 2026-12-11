<!-- section: Changed -->
- The MCP server's instructions now teach the shortest first-use path for
  a known workspace: `ripr_refresh`, then `ripr_list_gaps`, then one read
  (`ripr_get_gap` or `ripr_get_repair_card`, not both).
  `ripr_workspace_status` is for diagnosis and polling, not a required
  first call (#17287).
