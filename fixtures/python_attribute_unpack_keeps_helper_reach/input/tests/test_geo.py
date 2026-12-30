import pytest

from geo import distance


@pytest.mark.parametrize("lat", [-90, 90])
def test_boundary_ok(lat):
    assert distance(0, lat) == 90


def test_out_of_range():
    with pytest.raises(ValueError):
        distance(0, 91)
