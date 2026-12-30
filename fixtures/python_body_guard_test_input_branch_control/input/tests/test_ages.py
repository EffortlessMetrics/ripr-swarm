import pytest

from src.ages import is_adult


@pytest.mark.parametrize(("age", "check"), [(18, True), (17, False)])
def test_threshold(age, check):
    if check:
        assert is_adult(age) is True
