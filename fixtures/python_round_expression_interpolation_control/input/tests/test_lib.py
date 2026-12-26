import pytest
from src.lib import pretty_size


@pytest.mark.parametrize(
    "size,expected",
    [
        (1, "1 bytes"),
        (1024, "1.0 KB"),
        (1024 * 1024, "1.0 MB"),
        (1024 * 1024 + 5243, "1.0 MB"),
    ],
)
def test_pretty_size(size, expected):
    assert pretty_size(size) == expected
