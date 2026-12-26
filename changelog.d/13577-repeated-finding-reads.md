<!-- section: Changed -->
- `ripr check` on a large Rust workspace no longer repeats several
  workspace-wide searches for each finding. The search for a test in a dependent package runs
  once per changed function, and stops at once when no test's package depends
  on the changed one. The functions a test calls are looked up by name instead
  of scanning every function in the workspace for each call, and the type aliases
  and constants a formatting impl may involve are read once per changed
  function. Findings are unchanged (#13577).
