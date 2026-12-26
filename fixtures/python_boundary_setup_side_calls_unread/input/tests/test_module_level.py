from src.retries import module_level

ZERO = module_level(0)


def test_positive_count():
    assert module_level(2) == 2


def test_zero_count():
    assert ZERO == 0
