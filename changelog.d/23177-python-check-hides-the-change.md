<!-- section: Fixed -->
- Python: a test whose check hides the change is no longer credited: `{"a": f(3), "b": 1}["b"] == 1`, `[f(n) for n in [2]] == [4]` when both versions answer alike for 2, and a method called on the result such as `str(f(2)).strip()` (#23177).
