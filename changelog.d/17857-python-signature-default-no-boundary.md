<!-- section: Fixed -->
- Python: a changed parameter default on a signature line with a return
  annotation (`def __init__(self, *, fast: bool = True) -> None:`) no longer
  produces a repair card asking for a test at `True == None`. The `->` arrow
  was read as a `>` comparison. The finding keeps its class and now carries
  no made-up boundary (#17857).
