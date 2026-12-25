from pkg.names_end_in_test import main


def test_flags_x():
    assert main(["xa"]) == 1


def test_accepts_nothing():
    assert main([]) == 0
