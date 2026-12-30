<!-- section: Fixed -->
- Python: a `conftest.py` that binds `collect_ignore` with a type annotation (`collect_ignore: Final[list[str]] = []`, as tox does) is read like a plain assignment. Before, ripr could not read it and treated every test under that conftest as possibly not collected, so their findings read "cannot tell" (#21212).
