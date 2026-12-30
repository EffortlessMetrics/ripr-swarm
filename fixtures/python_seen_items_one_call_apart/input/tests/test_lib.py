from src.lib import unique


def test_unique():
    assert unique(["ada", "ada", "bob"]) == ["ada", "bob"]
