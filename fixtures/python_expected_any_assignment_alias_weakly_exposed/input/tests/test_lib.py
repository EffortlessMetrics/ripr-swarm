from unittest import mock

from src.lib import cfg

anything = mock.ANY


def test_cfg():
    assert cfg(2) == {"size": anything, "unit": anything}
