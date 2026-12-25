import pytest

from src.lib import unit


@pytest.mark.parametrize(
    ("size", "expected"),
    [
        (1, "B"),
        (1024, "KB"),
        (1024 * 1024, "MB"),
    ],
)
def test_unit(size, expected):
    assert unit(size) == expected
