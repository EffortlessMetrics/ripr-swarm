<!-- section: Fixed -->

- `ripr check -v` now attributes cold workspace preparation to a `preparing_workspace` phase, reports indexing progress on stderr for large workspaces (including JSON runs with `-v`), and prints end-to-end wall-clock timing that includes post-analysis work (#21570).
- Index unit progress now tracks cached parse insertion (not source reads ahead of `diff_main_index`), `--quiet` suppresses voluntary index disclosure on the analysis worker, `--quiet -v` keeps timing-only deferred completion, and held success allows heartbeats while the CLI finishes output (#21570).