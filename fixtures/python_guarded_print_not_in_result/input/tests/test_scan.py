from app.scan import check


def test_check():
    assert check(["a.key"]) == 1
