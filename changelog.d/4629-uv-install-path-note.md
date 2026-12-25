<!-- section: Docs -->
- The README and quickstart no longer show a bare `ripr` right after
  `uv tool install ripr-rs`: they run the installed executable by
  `"$(uv tool dir --bin)/ripr"` and say how to put uv's tool directory on PATH
  (`uv tool update-shell`, then a new shell) (#4629).
