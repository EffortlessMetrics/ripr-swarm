from src.elig import Eligible, Other


def test_check():
    assert Eligible().check(5) == True
    assert Other().check(3) == True


def test_check_through_a_local():
    other = Other()
    assert Eligible().check(4) == True
    assert other.check(3) == True
