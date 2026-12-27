from src.retries import conftest_fixture


def test_positive_count():
    assert conftest_fixture(2) == 2


def test_zero_count(zero):
    assert zero == 0
