<!-- section: Fixed -->
- Python: a changed `status_code` or `detail` of a `raise HTTPException(...)` in
  a FastAPI route now earns credit from a request test that pins it, when no
  other code can answer with that value. It read `static_unknown` before
  (#20407).
