import pytest

from fmt import rounding_by_fmt


@pytest.mark.parametrize(
    "fmt, value, expected",
    [("%.2f", 1.011, 1.01), ("%.0f", 1.5, 2.0), ("%i", 1.01, 1)],
)
def test_rounding_by_fmt(fmt, value, expected):
    assert rounding_by_fmt(fmt, value) == pytest.approx(expected=expected)
