<!-- section: Added -->
- MCP `ripr_prepare_repair`: an eligible committed Python gap with no MCP
  seam is still refused, but `next` is now `run_cli_repair` and carries
  `next.cli_repair_route` (`command`, `run_from`, `gap_id`, `base`, `phase`)
  for the gap-bound CLI repair. The route is withheld when saved tracked
  edits would make the CLI read the worktree. MCP does not run the command
  (#19904).
