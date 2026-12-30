<!-- section: Fixed -->
- Python: a test that already checks the changed function's result with
  `self.assertIn(f(..), items)` or `assert f(..) in items` no longer gets a
  ready repair card asking for a new exact check. The finding stays
  `weakly_exposed`; the Missing check names that membership assertion and
  the Safe next action says to run the test first (#17435).
