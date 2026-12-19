<!-- section: Fixed -->
- Python: a test that builds a dataclass inside `pytest.raises` no longer counts as checking a raise in its `__post_init__` when that method is `async`, is a generator, or the `dataclass` decorator is a local function of that name. In those cases building the class never runs the raise (#19746).
