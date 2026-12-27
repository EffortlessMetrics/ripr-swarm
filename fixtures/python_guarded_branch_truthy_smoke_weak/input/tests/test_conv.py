import pytest

from src.conv import to_bool


def test_truthy():
    assert to_bool("on")
