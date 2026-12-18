<!-- section: Fixed -->
- Python: a changed raise or guard in `__init__` or a plain `@dataclass`'s `__post_init__` is now credited when a test's `pytest.raises` body builds the class (`Config(retries=-1)`), as a body that calls a free function already was. The finding no longer reads `weakly_exposed` with advice to add the exception assertion the test already makes (#17856).
