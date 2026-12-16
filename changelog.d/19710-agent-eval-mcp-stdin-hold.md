agent-eval keeps an MCP session's stdin open until every request is answered, so the MCP routes no longer measure a refresh cancelled by stdin EOF (#19710).
