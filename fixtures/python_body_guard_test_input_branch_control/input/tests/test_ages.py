import pytest

from src.ages import is_adult


@pytest.mark.parametrize(("age", "expected"), [(18, True), (17, None)])
def test_threshold(age, expected):
    if expected is None:
        assert is_adult(age) is False
        return
    assert is_adult(age) is expected
