from src.lib import with_total


def test_the_first_value_closes_the_row():
    assert with_total(1, 2)[-1] == 1


def test_the_second_value_is_kept():
    row = with_total(1, 2)
    assert row[1] == 2
