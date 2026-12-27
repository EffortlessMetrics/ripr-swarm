from src.seq import nth


def test_nth_every_position():
    for i, ch in enumerate("abcde"):
        assert nth("abcde", i) == ch


def test_nth_from_the_end():
    assert nth("abcde", -1) == "e"
