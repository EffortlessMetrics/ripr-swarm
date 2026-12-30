<!-- section: Fixed -->
- Python: the report names the test that notices a boundary change also when the assertion that compares the result at the boundary is not the first strong one in that test, or when the test expects the message of an added guard with `pytest.raises(..., match=...)`. It used to say the observing test could not be singled out (#22157).
