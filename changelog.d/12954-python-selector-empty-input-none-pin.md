<!-- section: Fixed -->
- Python: a selection loop changed from `x > best` to `x >= best` no longer
  reads `exposed` just because a test also asserts `largest([]) is None`.
  The empty input never enters the loop, so that check cannot notice the
  change; beside literal value pins the finding stays `infection_unknown`
  (#12954).
