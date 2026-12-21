<!-- section: Internal / CI -->

- The admission workflow controls in `test_history_sync_scope.py` run each
  workflow step from a script file instead of one `bash -c` argument, so they
  keep their quoting under Git Bash on Windows. `test_trusted_bundle.py` now
  refuses to load under pytest or unittest discovery with a message naming
  its `--self-test` command, and its Windows bash lookup names every path it
  tried when it finds none (#19603).
