import pytest

from src.rows import RowMissing, find_row


def test_a_missing_row_is_refused():
    with pytest.raises(RowMissing, match="no row b"):
        find_row({"a": 1}, "b")


def test_a_row_is_found():
    assert find_row({"a": 1}, "a") == 1
