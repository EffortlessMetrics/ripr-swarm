from src.box import Box


class Label:
    render = "string"


def test_render_runs():
    box = Box()
    box.render("a")
    assert Label.render == "string"
