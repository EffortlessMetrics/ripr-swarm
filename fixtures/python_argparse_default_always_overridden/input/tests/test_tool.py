from tool import main


def test_over():
    assert main(["--maxkb", "9", "10"]) == 1


def test_under():
    assert main(["--maxkb", "9", "9"]) == 0
