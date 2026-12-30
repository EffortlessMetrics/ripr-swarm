import pytest

from src.stock import reserve


def test_a_count_out_of_range_is_refused():
    with pytest.raises(ValueError) as error:
        reserve(5, 9)
    assert str(error.value) == "invalid count"
    with pytest.raises(ValueError):
        reserve(5, 0)


def test_a_count_is_taken():
    assert reserve(5, 2) == 3
