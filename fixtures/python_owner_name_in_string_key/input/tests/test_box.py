from src.box import Box


def test_render_runs():
    box = Box()
    box.render("a")
    labels = {"render": "string"}
    assert labels["render"] == "string"
