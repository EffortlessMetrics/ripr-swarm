<!-- section: Changed -->
- `ripr init --agents` on its own (without `--ci` or `--mcp`) no longer
  creates a missing `ripr.toml`. That file pinned every built-in default,
  so later default changes would not reach a repository that only asked for
  agent instructions; `ripr check` now keeps its built-in defaults and
  language detection there, and the agent block describes that state. An
  existing `ripr.toml` is still kept, and plain `ripr init` still writes the
  policy file. The generated `ripr.toml` no longer cites internal spec or
  campaign ids, and drops the commented Perl fact-packet and Bun UB profile
  blocks; those settings stay documented in `docs/CONFIGURATION.md` (#17342).
