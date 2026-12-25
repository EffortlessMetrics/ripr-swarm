<!-- section: Fixed -->
- Where no default base resolves, such as a repository whose only branch is
  `trunk`, `ripr doctor` recommends a `ripr check` command that runs as printed
  instead of `ripr check --base REF`: another branch that lacks commits on
  `HEAD`, else `--base HEAD~1`, else (first commit) `--base HEAD --worktree`
  for uncommitted edits. A shallow clone or an unresolvable `analysis.base_ref`
  names the repair instead of a command (#17363).
