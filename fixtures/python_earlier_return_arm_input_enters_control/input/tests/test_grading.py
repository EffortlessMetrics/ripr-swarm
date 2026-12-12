from grading import grade


def test_grade():
    assert grade(95) == "A"
    assert grade(75) == "C"
