from unittest.mock import ANY

from src.lib import cfg


def test_cfg():
    assert cfg(2) == {"size": ANY, "unit": ANY}
