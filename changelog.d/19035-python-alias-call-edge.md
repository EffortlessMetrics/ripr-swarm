<!-- section: Fixed -->
- A Python function that a same-module caller binds to a local and calls through it (`parse = parse_basic` then `parse(...)`) is now followed like a bare call, so a test that reaches the caller is related to it (reach-only, `weakly_exposed` at most) instead of the finding reading `no_static_path` and asking for a test that already runs it (#19035).
