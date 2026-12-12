<!-- section: Fixed -->
- `ripr init --mcp` no longer hangs when `.mcp.json`, `.cursor/mcp.json` or
  `.codex/config.toml` is a FIFO or other special file. It now refuses the
  file by name and writes nothing (#19017).
