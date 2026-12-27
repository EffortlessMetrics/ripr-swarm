from src.label import label


def test_label():
    result = label(5)
    assert result is not None
    assert label(9) == "big"
