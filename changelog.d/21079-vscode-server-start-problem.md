<!-- section: Fixed -->
- VS Code: a `ripr` server that exists but cannot serve now shows
  `ripr: server failed` instead of `ripr: server missing`, says why (not
  executable, could not start, exited, did not respond, not a ripr language
  server, or not LSP compatible), names both versions when its release differs
  from the expected one, and copies its stderr to the output channel (#21079).
