from src.lib import take_limit


def test_take_limit():
    assert take_limit({"limit": 5}) == 5
