<!-- section: Fixed -->
- Python: removing a value from a set checked against an environment
  variable (`value = os.environ.get(...)`, then `value in {...}`) no longer
  reads `exposed` when no test sets the variable to the removed value. The
  finding is `weakly_exposed` and names the value to test (#17643).
