<!-- section: Fixed -->
- Python: the boundary `missing_input` advice is no longer withheld for a method call on a display of constants (`{"enabled": False}.get("enabled")`, `[1, 2].count(x)`) or for a builtin call after a lambda or comprehension that reuses the builtin's name elsewhere (#19513).
