from src.seq import nth


def test_nth_every_position():
    for i, ch in enumerate("abcde"):
        assert nth("abcde", i) == ch
