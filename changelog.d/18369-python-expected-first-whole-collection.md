<!-- section: Fixed -->
- Python: a whole-collection assertion written expected-first, such as `assert {"mode": "fast"} == whole_config()`, now credits a changed dict or list element the same way `assert whole_config() == {...}` does. Before, it read `weakly_exposed` and asked for a stronger test (#18369).
