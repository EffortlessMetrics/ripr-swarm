<!-- section: Fixed -->
- `ripr pilot` and `ripr agent repair` no longer start a repair on the returned value of a comparison such as `s.len() >= 8` that a test already calls. Any exact check of the result closed that repair as `improved`, also one far from the limit that passes before and after the change. ripr now says the test must pin the boundary value (#23030).
