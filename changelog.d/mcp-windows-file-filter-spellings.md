<!-- section: Fixed -->
- MCP on Windows: `ripr_list_gaps` accepts an absolute `file` filter under the
  workspace root in the spellings clients send (plain drive paths with either
  separator, or a lower-case drive) instead of refusing it against the
  canonical verbatim root, and a relative filter written with backslashes
  narrows to its file instead of returning an empty page (#20653).
