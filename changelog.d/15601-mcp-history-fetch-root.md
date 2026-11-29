<!-- section: Fixed -->
- On Windows, the MCP `ripr_refresh` recovery for a shallow clone prints
  `git -C "<root>" fetch --unshallow` with the root spelled like every other
  printed command: forward slashes and no `\\?\` prefix. It printed the
  canonical root raw (#15601).
