from src.retries import body_and_fixture


def test_positive_count(zero):
    assert body_and_fixture(2) == 2
