import pytest

from deadline import Deadline


def test_shift():
    assert Deadline(10).shift(5) == 15


def test_shift_unscheduled():
    with pytest.raises(RuntimeError, match="cannot shift: not scheduled"):
        Deadline(None).shift(1)
