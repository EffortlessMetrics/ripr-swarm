from swallow.fees import open_fee, plain_fee


def test_plain_fee():
    assert plain_fee(2) == 6


def test_open_fee(tmp_path):
    with open(tmp_path / "out.txt", "w"):
        assert open_fee(2) == 6
