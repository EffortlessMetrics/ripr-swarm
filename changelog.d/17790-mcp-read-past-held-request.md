<!-- section: Fixed -->
- `ripr mcp --stdio` keeps reading input past one gap or repair read written
  while a `ripr_refresh` runs, so `ripr_workspace_status`, `ping` and a
  cancellation sent after it are answered during the refresh instead of
  after it; a cancelled held read is dropped unanswered (#17790).
