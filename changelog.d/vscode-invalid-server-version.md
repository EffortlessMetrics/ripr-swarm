<!-- section: Fixed -->
- VS Code: a `ripr.server.version` that is not a full version, such as `latest` or `0.11`, no longer stops the extension from activating. Before, every `ripr` command failed as not found, with nothing naming the setting. The extension now starts, says the setting is invalid, and says how to fix it (#21976).
