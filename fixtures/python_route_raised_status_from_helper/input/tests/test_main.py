import pytest
from fastapi.testclient import TestClient

from main import app


@pytest.fixture
def client():
    return TestClient(app)


def test_missing(client):
    response = client.get("/items/_bar")
    assert response.status_code == 404
