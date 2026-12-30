<!-- section: Fixed -->
- Python: a two-argument `round` over an arithmetic expression, including one rendered through an f-string interpolation, no longer reads `exposed` when every strong related input makes the old and new expressions compute alike. It reads `weakly_exposed` and a related input the two versions split keeps `exposed` (#16973).
