from unittest import mock

from src.lib import cfg

anything = 6


def test_cfg():
    assert cfg(2) == {"size": anything, "unit": "px"}
