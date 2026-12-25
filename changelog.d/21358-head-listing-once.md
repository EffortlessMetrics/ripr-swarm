<!-- section: Changed -->
- `ripr check` no longer starts `git ls-tree` once or twice for every directory of a TypeScript workspace, and once for each Cargo target question, when a file in the working tree differs from `HEAD`. One listing answers them all (#21358).
