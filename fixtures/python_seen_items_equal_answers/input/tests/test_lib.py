from src.lib import unique


def test_unique():
    assert unique(["ada", "bob", "ada"]) == ["ada", "bob"]
