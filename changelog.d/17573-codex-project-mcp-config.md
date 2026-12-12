<!-- section: Added -->
- `ripr init --agents codex --mcp` writes the `ripr` MCP server to the
  project's `.codex/config.toml`, which Codex loads once you trust the
  project. Before, only Claude Code (`.mcp.json`) and Cursor
  (`.cursor/mcp.json`) could get a project MCP setup from `init`, and the
  agent block's `Setup: ripr init --mcp` line pointed `AGENTS.md` readers at a
  file Codex never reads. An existing Codex config is only appended to; an
  existing `ripr` server is kept, even with `--force` (#17573).
