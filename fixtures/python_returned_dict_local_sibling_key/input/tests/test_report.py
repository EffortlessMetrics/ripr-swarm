from src.report import build


def test_build():
    assert build([1, 2])["errors"] == []
