import pytest

from src.buffers import take


def test_a_negative_size_is_refused():
    with pytest.raises(ValueError, match=r"^size \(n\)"):
        take([1, 2], -1)


def test_a_size_takes_items():
    assert take([1, 2, 3], 2) == [1, 2]
