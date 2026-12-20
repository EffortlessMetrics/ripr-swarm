<!-- section: Fixed -->
- A Python method that stores a changed `self.<field>` and returns `self` no longer reads `exposed` for a test that only compares the returned object with the receiver (`r = c.add(3); assert r == c`). The test passes on both versions, so the finding is now `weakly_exposed`; an assertion that reads the field from the result (`r.total == 6`) keeps its credit (#19495).
