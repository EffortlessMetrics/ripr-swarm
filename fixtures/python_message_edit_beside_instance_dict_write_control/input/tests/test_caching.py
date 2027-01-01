import pytest

from src.caching import cached


def test_a_cache_that_cannot_be_used_is_refused():
    with pytest.raises(TypeError, match="None$"):
        cached(None)
    with pytest.raises(TypeError, match="callable"):
        cached(3)


def test_a_cache_is_kept():
    assert cached(dict) is dict
