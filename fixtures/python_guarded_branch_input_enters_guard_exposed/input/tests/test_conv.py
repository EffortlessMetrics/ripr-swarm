import pytest

from src.conv import to_bool


def test_mixed_case():
    assert to_bool("ON") is True
