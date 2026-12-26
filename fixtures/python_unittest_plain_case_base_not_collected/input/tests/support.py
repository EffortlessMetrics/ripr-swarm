class TestCase:
    """Shared assertion helpers; not a unittest case."""

    def assertEqual(self, first, second):
        assert first == second
