<!-- section: Fixed -->
- Python: a test that binds `v = Class(...)` and then rebinds `v` through a tuple, chained, starred, bracketed, annotated or `;`-separated assignment (`v, old = old, v`) no longer reads as calling the changed method on the first object. It now reads `weakly_exposed` instead of `exposed` (#17878).
