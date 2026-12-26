import pytest

from src.clip import clip


def test_clip_keeps_a_prefix():
    assert clip("abc", 1) == "a"


def test_clip_rejects_an_end_past_the_region():
    with pytest.raises(IndexError):
        clip("abc", 99)


def test_clip_rejects_a_negative_end():
    with pytest.raises(ValueError):
        clip("abc", -5)
