<!-- section: Fixed -->
- Python: an edit to the annotation of a local variable (`env: int = None` to
  `env: str = None` inside a function) no longer gives a finding. Python never
  evaluates that annotation, so no test can notice it (#23256).
- Python: an annotation-only edit keeps its finding when the line holds a
  second statement after a `;`, or when an annotation holds a walrus, a
  `yield` or a call, at module scope too (#23256).
