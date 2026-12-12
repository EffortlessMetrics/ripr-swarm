<!-- section: Fixed -->
- `ripr mcp` tool replies for an unusable workspace root now name the cause
  and next step (for example "the configured root does not exist ... check
  the path for typos") and carry `data.root_error_code`, instead of only
  "the workspace root is not usable". Before, an agent had to read the
  workspace status to learn the cause, because the startup warning goes to
  stderr, which MCP hosts do not show the model (#17445).
