<!-- section: Fixed -->
- `ripr check` no longer aborts with a stack overflow on a TypeScript
  workspace that holds a directory symlink and a deeply nested source file:
  the scan that decides whether a file imports through the link now parses
  behind the same nesting budget and parse worker as every other TypeScript
  parse, and a refused file is checked by its raw text instead (#17468).
