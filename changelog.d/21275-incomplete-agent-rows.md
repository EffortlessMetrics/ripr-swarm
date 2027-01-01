<!-- section: Fixed -->
- `ripr check --format agent` lists the changed lines it has findings on when
  the analysis is incomplete, under the same `stop=analysis incomplete` line.
  Before, one test title ripr could not read, or one changed C file, left an
  agent with counts and no line to look at (#21275).
