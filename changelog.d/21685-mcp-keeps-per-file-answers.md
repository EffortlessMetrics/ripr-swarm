<!-- section: Changed -->
- The MCP server keeps the per-file answers of its index passes between
  refreshes, as the editor server does, so a refresh after an edit no
  longer reads every unchanged test file's renamed imports and assertions
  again. Responses are unchanged (#21685).
