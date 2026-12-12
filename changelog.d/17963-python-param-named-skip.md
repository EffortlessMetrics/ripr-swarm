<!-- section: Fixed -->
- Python now recognizes a module-level `skip = pytest.mark.skip(reason=...)` inside `pytest.param(..., marks=[skip])` and `marks=(skip,)`. The reader keeps the cases that run and reports the test as skipped when every case skips (#17963).
