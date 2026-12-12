<!-- section: Fixed -->
- Python now recognizes a module-level `skip = pytest.mark.skip(reason=...)` inside `pytest.param(..., marks=[skip])` and `marks=(skip,)`. It also recognizes `pytest.mark.skipif(True, reason="disabled")` inline or through that name, alone or in a literal sequence. The reader keeps the cases that run and reports the test as skipped when every case skips (#17963).
