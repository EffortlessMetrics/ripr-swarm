<!-- section: Fixed -->
- Python: `pytest.xfail(...)` in a requested fixture or setup hook is read as the same activation control as a skip instead of crediting the change as `exposed`, and a bare annotation (`db: int`) no longer stops a nearer fixture from replacing a skipping one (#18278).
