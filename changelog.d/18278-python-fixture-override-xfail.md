<!-- section: Fixed -->
- Python: `pytest.xfail(...)` in a requested fixture or setup hook is read as the same activation control as a skip instead of crediting the change as `exposed`, and a skipping setup hook (`setup_module`, `setUp`, `pytest_runtest_setup`) that a later `def` of the same name replaces no longer withholds the credit (#18278).
