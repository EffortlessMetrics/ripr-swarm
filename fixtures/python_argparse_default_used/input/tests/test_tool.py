from tool import main


def test_d():
    assert main(["501"]) == 1
    assert main(["500"]) == 0
