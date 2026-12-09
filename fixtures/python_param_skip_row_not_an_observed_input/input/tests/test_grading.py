import pytest

from grading import grade


@pytest.mark.parametrize(
    "score, expected",
    [
        pytest.param(75, "C", marks=pytest.mark.skip(reason="later")),
        (10, "F"),
    ],
)
def test_grade(score, expected):
    assert grade(score) == expected
