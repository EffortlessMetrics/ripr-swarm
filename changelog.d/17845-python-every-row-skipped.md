<!-- section: Fixed -->
- Python: a pytest parametrize table whose every row carries an unconditional `pytest.mark.skip` no longer credits its assertions. pytest skips each case, so the test now reads as skipped, as a `pytest.mark.skip` on the test itself does (#17845).
