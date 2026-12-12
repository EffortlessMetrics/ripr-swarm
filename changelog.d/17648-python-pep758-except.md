<!-- section: Fixed -->
- Python: a changed file that uses Python 3.14 `except A, B:` without parentheses (PEP 758) no longer gets the advice to fix its syntax. The parser does not read that form yet, so the limitation now says so and names `except (A, B):` as the equivalent form it reads (#17648).
