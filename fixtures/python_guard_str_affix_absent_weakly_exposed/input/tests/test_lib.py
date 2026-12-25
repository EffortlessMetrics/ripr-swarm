from src.lib import language


def test_language():
    assert language("docs/intro.md") == "text"
    assert language("build.rs") == "other"
