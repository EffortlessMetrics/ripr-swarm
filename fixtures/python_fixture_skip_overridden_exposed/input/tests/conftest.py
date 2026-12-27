import pytest


@pytest.fixture
def db():
    pytest.skip("no database in this environment")
