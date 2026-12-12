<!-- section: Docs -->
- `ripr doctor` now says that ripr reads only `ripr.toml` when it finds a `[tool.ripr]` table in `pyproject.toml` or a `ripr` key in `package.json` and no `ripr.toml`, and `docs/CONFIGURATION.md` states it. The `ripr init` `[languages]` template no longer cites specs, campaigns or Cargo features and `ripr.toml.example` shows `[languages.python]` (#17935).
