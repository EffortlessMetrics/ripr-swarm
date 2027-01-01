from src.lib import pairs


def test_pairs():
    assert pairs([1, 2, 3])["a"] == 1
