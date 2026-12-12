<!-- section: Fixed -->
- A ripr binary built without the Python adapter, run on a Python project whose
  `ripr.toml` sets no `[languages] enabled` list, now names the changed Python
  files it could not analyze and marks the run incomplete, instead of leaving
  them out without a word (#17502).
