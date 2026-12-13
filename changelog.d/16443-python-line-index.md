<!-- section: Fixed -->
- `ripr check` builds a Python file's line, indentation and triple-quote facts once
  for its guard, early-exit and match-arm walks instead of once per changed line,
  which trims the per-line cost of a diff with hundreds of changed lines in one
  function (#16443).
