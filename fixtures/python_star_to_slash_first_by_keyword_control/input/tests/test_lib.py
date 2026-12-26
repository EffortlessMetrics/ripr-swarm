from src.lib import load


def test_load():
    assert load(fp="1") == 1.0
