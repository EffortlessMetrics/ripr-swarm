from src.labels import label


def test_label():
    assert label(" ab ") == "short"
