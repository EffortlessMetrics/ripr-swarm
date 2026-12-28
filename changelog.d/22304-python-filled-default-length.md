<!-- section: Fixed -->
- Python: a changed condition on a list's length is now credited when the function first fills in a missing list (`if items is None: items = []`, `items = items or []`). ripr used to report such a condition as weakly tested even with tests on both sides, and named no input that would close it (#22304).
