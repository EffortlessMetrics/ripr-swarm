from src.lib import display_name


def test_display_name_falls_back_without_a_name():
    assert display_name(None, "guest") == "guest"
