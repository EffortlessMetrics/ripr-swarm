from src.words import singular


def test_singular_rows():
    for word, expected in (("cats", "cat"), ("dogs", "dog")):
        assert singular(word) == expected
