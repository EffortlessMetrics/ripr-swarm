<!-- section: Fixed -->
- Python: a private method reached only through another method of its class (`Parser.parse` calling `self._split`, or `__init__` when a test constructs the class) now relates the tests that call that method as weak `helper_owner_call` reach, instead of a `no_static_path` that asked for a test that already exists. It never reads `exposed` (#18332).
