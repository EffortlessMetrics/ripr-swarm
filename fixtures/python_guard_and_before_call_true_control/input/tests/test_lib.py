from src.lib import display_name


def test_display_name_reads_a_given_name():
    assert display_name("ada", "guest") == "member"
