<!-- section: Fixed -->
- `ripr pilot` and `ripr agent brief` no longer count the unchanged last lines
  of an edited function as changed when new code follows it. Pilot could lead
  with an untouched `Ok(())` as "a line you changed" (#16230).
