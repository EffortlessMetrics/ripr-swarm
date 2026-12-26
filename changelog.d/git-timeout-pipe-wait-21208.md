<!-- section: Fixed -->
- A Git call that runs past `--git-timeout` (or the editor's `gitTimeoutMs`)
  now returns within a quarter of a second of being stopped. It used to wait
  up to five more seconds when a helper that Git had started was still
  holding its output, so `ripr check --git-timeout 1` against a hanging Git
  took 36 seconds and now takes under 8 (#21208).
