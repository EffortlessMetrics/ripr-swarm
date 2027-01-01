<!-- section: Fixed -->
- Python: an edit that changes a binary or unary operator inside the annotation of a function
  local (`env: dict | None = None` to `env: dict & None = None`) gives no
  finding, like any other annotation-only edit there: Python never evaluates
  that annotation. At module or class level the edit keeps its finding
  (#21137).
