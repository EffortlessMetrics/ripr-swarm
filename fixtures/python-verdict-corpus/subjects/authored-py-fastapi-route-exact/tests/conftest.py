import pytest
from fastapi.testclient import TestClient

from orders import app


@pytest.fixture
def client():
    return TestClient(app)
