<!-- section: Fixed -->
- Python: a module-level `client = TestClient(app)` in a test file now
  identifies the route's application, so a route edit that such a test
  asserts is no longer reported `static_unknown` (#20397).
