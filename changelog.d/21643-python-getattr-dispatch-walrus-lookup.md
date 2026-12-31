<!-- section: Fixed -->
- Python: a same-class `getattr` name dispatch bound by the test of an `if` (`if (handler := getattr(self, "on_" + kind, None)) is not None: handler(x)`) now relates the tests that call the dispatching method, as the same weak reach the assigned form already gives (#21643).
