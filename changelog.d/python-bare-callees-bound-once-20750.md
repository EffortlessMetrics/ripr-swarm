<!-- section: Fixed -->
- Python same-module callee discovery no longer re-scans an entire function body
  for every repeated bare call of the same name, so a test with thousands of
  `assert f0(i) == i` lines is linear in assertion count instead of quadratic
  (#20750).