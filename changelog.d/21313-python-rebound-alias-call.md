<!-- section: Fixed -->
- Python: `a = helper; [a(x) for a in items]` no longer counts as a call of
  `helper`, so the tests of that function are not listed for it (#21313).
