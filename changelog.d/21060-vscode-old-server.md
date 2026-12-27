<!-- section: Fixed -->
- VS Code: when `ripr.server.path`, `ripr.server.version` or `PATH` selects a
  ripr that is too old for the extension, such as 0.10.0 with the 0.11
  extension, the error now names that version and the setting to change. Before,
  it said the server was "not LSP compatible" and asked for an existing
  executable (#21060).
