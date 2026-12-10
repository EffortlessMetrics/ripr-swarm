<!-- section: Fixed -->
- Python: a change in a method reached only through a local bound to the receiver's class (`cls = type(self)` or `cls = self.__class__` in an instance method, then `cls._helper(...)`) no longer says "No Python test references" the method when a test calls the caller. It now names the `python_transitive_reach_unresolved` limitation through that caller (#17472).
