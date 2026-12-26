import pytest

from scale import band


def test_band():
    assert band("1000000") == pytest.approx(3000000)
