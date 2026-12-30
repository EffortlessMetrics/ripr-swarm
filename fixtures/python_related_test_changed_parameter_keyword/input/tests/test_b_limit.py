from src.session import expired


def test_limit():
    assert expired(5, max_age=10) == 5
