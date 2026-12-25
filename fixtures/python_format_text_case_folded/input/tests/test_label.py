from label import label


def test_label():
    assert label('Box', 2).lower() == 'box has 2 items'
