<!-- section: Fixed -->
- `ripr check --diff PATH` with uncommitted files no longer tells you to rerun the same `ripr check` when it withholds the repair start: it says the check read a patch, not Git revisions, and to commit, then run `ripr check` without `--diff` (#17128).
