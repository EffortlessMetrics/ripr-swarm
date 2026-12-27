<!-- section: Fixed -->
- Python: a test whose every assertion sits behind a condition the test does
  not set, such as `if not os.environ.get("RUN_SLOW"): return` before the
  assertions or assertions under `if sys.platform == "win32":`, no longer
  credits an edit as `exposed` or `weakly_exposed`. ripr reads the guard like a conditional skip
  and names its line and condition. A branch on a parameter, fixture or local
  value keeps the test's credit (#17881).
