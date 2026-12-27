from src.sizes import label


def test_label_at_ten():
    size = 10
    assert label(size) == "big"
