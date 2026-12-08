<!-- section: Changed -->
- `ripr check --help` and `ripr --help` now fit an 80-column terminal. The
  check help's `--quiet` and `--timeout` lines say what they do in plain words
  instead of internal terms, and its first example is a command you can run
  as written (`ripr check src/lib.rs`, not `ripr check [src/lib.rs]`) (#17342).
