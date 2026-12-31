import pytest

from src.rows import RowMissing, find_row


def test_a_missing_row_is_refused():
    with pytest.raises(RowMissing, match="no row b") as error:
        find_row({"a": 1}, "b")
    assert error.value.status == 404


def test_a_row_is_found():
    assert find_row({"a": 1}, "a") == 1
