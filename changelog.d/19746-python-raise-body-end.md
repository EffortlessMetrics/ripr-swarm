<!-- section: Fixed -->
- Python: a test that builds a class inside `pytest.raises(...) as err` and then checks `str(err.value)` after the `with` block now counts as checking a changed raise in the constructor. Before, the check after the block hid the block's contents, and the finding stayed weakly exposed (#19746).
