from label import label


def test_label():
    assert label('Box', 2) == 'Box has 2 items'
