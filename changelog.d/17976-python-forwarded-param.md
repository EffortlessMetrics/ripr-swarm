<!-- section: Fixed -->
- Python: an edit that drops a forwarded parameter (or replaces it with `None` when the default is `None`) no longer reads `exposed` when no related test passes that parameter; it reads `weakly_exposed` and names the parameter to pass (#17976).
