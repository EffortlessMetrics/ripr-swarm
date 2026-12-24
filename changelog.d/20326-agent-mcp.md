<!-- section: Docs -->
- The editor-agent guide's after-snapshot command now uses the pilot default
  mode, and its verify command creates the output directory first, so the
  documented sequence runs from a fresh checkout (#20326)
- The agent, repair and MCP docs say that status and review summaries print
  to stdout, list the missing MCP failure codes and say which call returns
  `id_ambiguous`, give the
  current `tools/list` size, put the Rust `--test-result` text in the ordinary
  repair sequence and send Claude to its own instruction files (#20326)
