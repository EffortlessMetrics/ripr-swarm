import pytest
from src.core import join_items


@pytest.mark.parametrize("args, expected", [([["1", "2", "3"]], "1, 2 and 3")])
def test_join_items(args, expected):
    assert join_items(*args) == expected
