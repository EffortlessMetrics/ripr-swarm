<!-- section: Fixed -->
- `ripr doctor` no longer hangs forever when the project has a FIFO (named pipe) at `.mcp.json`, `.vscode/mcp.json` or `.cursor/mcp.json`. Such a config is now treated as unreadable, so doctor finishes and does not list it as launching `ripr` by name (#18877).
