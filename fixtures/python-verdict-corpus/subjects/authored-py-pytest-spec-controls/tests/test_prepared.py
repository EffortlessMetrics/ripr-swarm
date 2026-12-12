from demo.prepared import post


def test_post():
    assert post("ok") == "OK"
