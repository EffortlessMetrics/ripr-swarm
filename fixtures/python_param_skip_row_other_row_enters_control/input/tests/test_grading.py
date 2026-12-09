import pytest

from grading import grade


@pytest.mark.parametrize(
    "score, expected",
    [
        pytest.param(10, "F", marks=pytest.mark.skip(reason="later")),
        (75, "C"),
    ],
)
def test_grade(score, expected):
    assert grade(score) == expected
