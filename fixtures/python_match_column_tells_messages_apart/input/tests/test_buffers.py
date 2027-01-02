import pytest

from src.buffers import take


@pytest.mark.parametrize(
    "size, message",
    [
        (-1, "^size"),
        (-2, "for an empty list"),
    ],
)
def test_a_negative_size_is_refused(size, message):
    with pytest.raises(ValueError, match=message):
        take([1, 2], size)


def test_a_size_takes_items():
    assert take([1, 2, 3], 2) == [1, 2]
