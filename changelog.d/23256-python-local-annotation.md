<!-- section: Fixed -->
- Python: an edit to the annotation of a local variable (`env: int = None` to
  `env: str = None` inside a function) no longer gives a finding. Python never
  evaluates that annotation, so no test can notice it (#23256).
