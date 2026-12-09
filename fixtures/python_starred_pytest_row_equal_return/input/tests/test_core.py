import pytest
from src.core import join_items


@pytest.mark.parametrize("args, expected", [([["one", "two"]], "one and two")])
def test_join_items(args, expected):
    assert join_items(*args) == expected
