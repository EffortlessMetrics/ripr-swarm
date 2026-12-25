from src.lib import join


def test_join():
    assert join([7]) == "7"
    assert join([7, 8]) == "7, 8"
