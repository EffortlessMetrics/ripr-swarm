<!-- section: Fixed -->
- Changing a ripr setting that restarts the server (`ripr.baseRef`,
  `ripr.check.mode`, `ripr.enabled`, `ripr.server.path`, `ripr.server.args`) in
  VS Code no longer raises a "didChangeConfiguration failed: Starting server
  failed" error popup. Settings that apply without a restart still reach the
  running server (#20400).
