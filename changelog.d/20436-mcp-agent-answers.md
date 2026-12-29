<!-- section: Fixed -->
- After a refresh, MCP `ripr_workspace_status` reports the `ripr.toml` that refresh loaded instead of the one server startup saw, and refresh and list answers name `[languages] enabled` when a changed language was left out. (#20436)
- MCP refresh and `ripr_get_gap` answers for Python, TypeScript and JavaScript carry the preview status and confidence cap `ripr check --format json` reports, also when nothing was found. (#20438)
- The verify command in an MCP gap for a nested package includes the directory it runs from. (#20433)
- An MCP request that reuses the id of one still running is refused by name, and the running request still gets its reply. (#20442)
- `ripr_prepare_repair` no longer calls a committed snapshot a saved-worktree one when uncommitted Rust files hold a repair back, and its next refresh keeps the snapshot's base. (#20514)
- Every `ripr_refresh` result says which source was requested and which one ran. (#20515)
