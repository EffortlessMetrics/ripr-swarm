<!-- section: Fixed -->
- Python: a changed `<` or `<=` in a returned chain (`return 0 <= n < 10`), in brackets, after `not`, inside `bool(..)` or before a trailing comment no longer reads `exposed` when every test input gives both versions the same result (#22036).
