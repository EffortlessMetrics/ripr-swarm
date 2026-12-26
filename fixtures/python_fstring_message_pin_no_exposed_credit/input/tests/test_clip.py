import pytest

from src.clip import clip


def test_clip_keeps_a_prefix():
    assert clip("hello", 2) == "he"


def test_clip_rejects_a_negative_end():
    with pytest.raises(ValueError, match="end must be -1"):
        clip("hello", -2)
