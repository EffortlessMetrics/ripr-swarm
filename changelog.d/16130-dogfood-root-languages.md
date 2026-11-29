<!-- section: Internal / CI -->
- The repository root carries `ripr.toml` with `[languages] enabled = ["rust",
  "typescript", "python"]`, as public `ripr` does, so ripr's own PR evidence
  analyzes the VS Code extension's TypeScript and the Python tooling instead of
  reporting them as unanalyzed. Tests that ran committed fixtures in place, or
  temporary roots under the checkout's `target/`, now run under their own
  configuration boundary so the root policy does not become theirs (#16130).
