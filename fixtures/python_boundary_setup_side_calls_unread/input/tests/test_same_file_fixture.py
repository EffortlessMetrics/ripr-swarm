import pytest

from src.retries import same_file_fixture


@pytest.fixture
def zero():
    return same_file_fixture(0)


def test_positive_count():
    assert same_file_fixture(2) == 2


def test_zero_count(zero):
    assert zero == 0
