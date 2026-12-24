import clips


def test_clip():
    assert clips.clip("abcdef", 3) == "abc"
    assert clips.title("a" * 90) == "a" * 80
