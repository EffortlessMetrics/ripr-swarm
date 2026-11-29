<!-- section: Changed -->
- The old-file line of a finding on removed code now shows wherever the
  finding is read in detail. The `source:` line of `--format human-full`, LSP
  hover and the agent format's `stop=` reason end with `(old line N)`, the MCP
  gap document carries `base_line` beside its unchanged `location`, and the
  MCP brief prints `source: base_deleted (old line N)`. When several removed
  lines share one editor position, hover lists the others with their old
  lines. Nothing is printed for a finding that has no old line (#15335).
