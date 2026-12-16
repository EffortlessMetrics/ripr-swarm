<!-- section: Fixed -->
- Python: a test that only replaces or deletes the changed method on its class
  (`Version.bump = staticmethod(...)`, `del Version.bump`) is no longer linked
  to it by file name, so the finding reads `no_static_path` in place of a
  `weakly_exposed` gap that listed that test as related (#19506).
