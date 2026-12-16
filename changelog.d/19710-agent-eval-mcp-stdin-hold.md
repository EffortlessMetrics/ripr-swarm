<!-- section: Internal / CI -->
- `cargo xtask agent-eval` keeps an MCP session's stdin open until every request is answered, so the MCP routes no longer measure a refresh that `ripr mcp --stdio` cancelled on stdin EOF (#19710).
