import pytest

from src.clip import clip


def test_clip_keeps_a_prefix():
    assert clip("abc", 2) == "ab"


def test_clip_rejects_cursor_left():
    with pytest.raises(ValueError, match="Cursor left movement"):
        clip("<abc", int("1"))


def test_clip_rejects_an_end_past_the_region():
    with pytest.raises(IndexError, match="past the painted region"):
        clip("abc", int("99"))
