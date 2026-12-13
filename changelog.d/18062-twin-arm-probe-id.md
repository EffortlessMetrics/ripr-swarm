<!-- section: Fixed -->
- `ripr agent card`, `ripr repair` and the MCP repair verdict now resolve a
  `probe:` finding id shared by identical arms in one function (two
  `None => return false,` arms) to the arm on the change. The id stays
  ambiguous only when several candidates changed. Ambiguous candidates now
  name their line, so identical arms read differently (#18062).
