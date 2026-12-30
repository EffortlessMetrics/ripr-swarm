<!-- section: Fixed -->
- A suggested Python field assertion no longer uses a variable name of the
  changed code as if the test had it. `response.raw_headers = ...` in starlette
  suggested `assert response.raw_headers == ...` for a test whose `response` is
  the HTTP client's. It now reads `assert <object>.raw_headers == ...` and says
  that `response` is the name in the changed code (#22539).
