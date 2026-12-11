<!-- section: Changed -->
- On a Python or TypeScript finding with no repair start, `ripr check` no
  longer says the spot list "covers Rust files only" and calls it a terminal
  state. Those languages can start from a gap (`ripr agent repair --gap-id`),
  so the line now names what is missing: a Git base for a `--diff` run, or a
  startable repair packet (#17401).
