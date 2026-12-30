<!-- section: Internal / CI -->
- Package checks now compare the pip-installed wheel with the selected
  commit's source tree, Cargo.lock and expected Python version before
  reporting a verified executable (#4624, #2769).
