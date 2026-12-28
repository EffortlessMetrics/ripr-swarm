<!-- section: Fixed -->
- Python: a changed condition on a list's length is now credited when the function first fills in a missing list (`if items is None: items = []`, `items = items or []`). ripr used to report such a condition as weakly tested even with tests on both sides, and named no input that would close it (#22304).
- Python: a test that expects an error from `f(None)` no longer counts as a test of the other side of an added length condition, unless the function first fills the missing list in: `len(None)` fails before the condition decides anything (#22304).
