<!-- section: Fixed -->

- `ripr check -v` now attributes cold workspace preparation to a `preparing_workspace` phase, reports indexing progress on stderr for large workspaces (including JSON runs with `-v`), and prints end-to-end wall-clock timing that includes post-analysis work (#21570).