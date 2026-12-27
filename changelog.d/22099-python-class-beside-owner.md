<!-- section: Fixed -->
- Python: a class in the module no longer hides an edit no test notices (#22099).
  `return bool(first or second == 2)` next to an unrelated `class Conf` now
  reads `weakly_exposed` when every test passes `first=1`. It stays `exposed`
  when a class or function that a test uses leads back to the edited one.
  An edited method keeps its existing reading.
