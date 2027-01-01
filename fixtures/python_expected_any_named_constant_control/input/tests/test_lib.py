import enum

from src.lib import cfg


class Size(enum.IntEnum):
    ANY = 6


def test_cfg():
    assert cfg(2)["size"] == Size.ANY
