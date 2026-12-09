<!-- section: Fixed -->
- Python now verifies that `assertAlmostEqual` is bound to a unittest instance before crediting it as an exact-value check. An instance method can call it through `self`, an instance parameter named `cls`, or zero-argument `super()` (#7567).
