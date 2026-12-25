from src.lib import cfg


def test_cfg():
    from unittest.mock import ANY

    assert cfg(2) == {"size": ANY, "unit": ANY}
