from clip import clip


def test_clip():
    assert clip(3, depth=2) == 3
