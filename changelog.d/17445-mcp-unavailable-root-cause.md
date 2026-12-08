<!-- section: Fixed -->
- `ripr mcp` tool replies for an unusable workspace root now name the cause
  and next step (for example "the configured root does not exist ... check
  the path for typos") and carry `data.root_error_code`, instead of only
  "the workspace root is not usable"; the cause was printed to stderr only,
  which MCP hosts do not show the model (#17445).
