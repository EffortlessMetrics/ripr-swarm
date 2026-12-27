import pytest

from src.retries import conftest_fixture


@pytest.fixture
def zero():
    return conftest_fixture(0)
