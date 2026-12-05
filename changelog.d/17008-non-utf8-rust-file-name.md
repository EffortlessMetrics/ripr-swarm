<!-- section: Fixed -->
- A changed Rust file whose name is not valid UTF-8 (git spells it C-quoted,
  for example `"src/bad\377.rs"`) is no longer silently dropped: `ripr check`
  and the MCP refresh now report the run as incomplete with a typed
  limitation naming the file (invalid bytes shown as `%XX`) and telling you to
  rename it to a UTF-8 name, instead of reading as a complete analysis (#17008).
