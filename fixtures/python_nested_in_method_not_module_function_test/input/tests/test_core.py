from pkg.core import render


def test_render():
    assert render("a") == "string"
    assert render(1) == "other"
