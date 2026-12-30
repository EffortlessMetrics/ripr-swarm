<!-- section: Fixed -->
- Python analysis of one long changed line is linear in line length: a
  60 KB f-string of `{x}` fields no longer restarts the f-string lexer at
  every field, and a long comparison chain stays on the existing linear
  path (#20753).
