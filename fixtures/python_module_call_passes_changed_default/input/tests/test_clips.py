import clips


def test_clip():
    assert clips.clip("abcdef", 3) == "abc"


def test_clip_keyword():
    assert clips.clip("abcdef", width=2) == "ab"
