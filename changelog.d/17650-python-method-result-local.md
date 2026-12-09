<!-- section: Fixed -->
- Python: a test that binds a method's result to a local and asserts on it (`response = View().patch_cache_headers(r)`, then `assert response["Cache-Control"] == expected`) now counts as observing the method's output, like the inline call. It no longer reads `weakly_exposed` with a request to add an assertion the test already makes (#17650).
