from app.svc import total


def test_total():
    result = total("3")
    assert result.lines == 1
