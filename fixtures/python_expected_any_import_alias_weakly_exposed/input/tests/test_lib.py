from unittest.mock import ANY as A

from src.lib import cfg


def test_cfg():
    assert cfg(2) == {"size": A, "unit": A}
