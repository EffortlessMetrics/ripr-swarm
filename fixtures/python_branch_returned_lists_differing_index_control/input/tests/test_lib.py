from src.lib import tier


def test_tier():
    assert tier(5)[0] == "base"
