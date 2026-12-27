from rules import P


def test_root_is_dir():
    assert P("").is_dir()
