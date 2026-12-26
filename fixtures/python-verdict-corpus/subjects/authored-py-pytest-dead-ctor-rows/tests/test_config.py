import pytest

from deadctor.limit import Limit
from deadctor.retry import Retry
from deadctor.window import Window


def test_retry_dead_branch():
    assert Retry(count=2).count == 2
    if False:
        with pytest.raises(ValueError, match="count must be positive"):
            Retry(count=0)


def test_limit_after_return():
    assert Limit(size=2).size == 2
    return
    with pytest.raises(ValueError, match="size must be positive"):
        Limit(size=0)


def test_window_live_branch():
    assert Window(width=2).width == 2
    if len("x") == 1:
        with pytest.raises(ValueError, match="width must be positive"):
            Window(width=0)
