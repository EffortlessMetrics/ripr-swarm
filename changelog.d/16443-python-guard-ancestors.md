<!-- section: Fixed -->
- Python guard and early-return checks now jump to enclosing statements,
  sibling branches and earlier exits, avoiding repeated scans of unrelated
  lines in large functions (#16443).
