from src.words import singular


def test_singular_drops_the_plural():
    assert singular("cats") == "cat"
