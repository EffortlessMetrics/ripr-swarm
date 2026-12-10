<!-- section: Fixed -->
- Python: a test that reaches the changed function only through a helper
  method of its own test class (`self.get_params()` returning the call) is now
  related to it, so the change reads `weakly_exposed` instead of
  `no_static_path` with advice to add a test that already exists. The
  relation is reach-only and never reads `exposed`. (#18924)
