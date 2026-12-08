from src.session import expired


def test_plain():
    assert expired(5) == 5
