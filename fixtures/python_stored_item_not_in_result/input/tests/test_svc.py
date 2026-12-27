from app.svc import put


def test_put():
    assert put({}, 3) == 3
