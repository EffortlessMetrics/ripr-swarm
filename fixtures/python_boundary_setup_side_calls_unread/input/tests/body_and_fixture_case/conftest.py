import pytest

from src.retries import body_and_fixture


@pytest.fixture
def zero():
    return body_and_fixture(0)
