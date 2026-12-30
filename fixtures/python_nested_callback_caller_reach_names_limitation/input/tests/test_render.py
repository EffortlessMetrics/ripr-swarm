from src.render import render


def test_render_pads_the_day():
    assert render(3, "day %d") == "day 03"
