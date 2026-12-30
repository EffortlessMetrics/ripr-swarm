<!-- section: Changed -->
- `ripr check` repeats faster on large Rust workspaces: the search for files that redefine `matches!` reuses its stored results and parses only the edited files. No finding changes (#11613).
